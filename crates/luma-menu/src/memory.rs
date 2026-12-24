// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2022 Aurora Wright, TuxSH
//! Memory that Rosalina takes from the SYSTEM region, and memory of other processes.
#![allow(unsafe_code)]

use core::fmt::{self, Display, Formatter};
use core::ops::Range;
use core::ptr;
use core::slice;

use ctru_sys::svc::{self, MemoryInfo, MemoryOperation, MemoryState, Permission};
use ctru_sys::{Handle, RawHandle, Result, ResultCode};
use luma_abi::svc::{MapFlags, ProcessInfo, system_info_type};

use crate::files::LumaFile;

const PAGE: u32 = 0x1000;

/// Zeroed pages at a fixed address. They count for the loader, not for Rosalina, whose region is
/// too small.
#[derive(Debug)]
pub struct SystemMemory {
    address: u32,
    size: u32,
}

impl SystemMemory {
    /// Rounds `size` up to whole pages. Fails if the address is in use.
    pub fn allocate(address: u32, size: u32) -> Result<Self> {
        let size = size.next_multiple_of(PAGE);
        let operation = MemoryOperation::ALLOC.with(MemoryOperation::REGION_SYSTEM);
        let permission = Permission::READ | Permission::WRITE;
        // SAFETY: the kernel only gives out pages that are not mapped yet.
        unsafe { luma_svc::control_memory(operation, address, 0, size, permission, true) }?;
        Ok(Self { address, size })
    }

    pub const fn address(&self) -> u32 {
        self.address
    }

    pub const fn size(&self) -> u32 {
        self.size
    }

    pub fn as_mut_slice(&mut self) -> &mut [u8] {
        let data = ptr::with_exposed_provenance_mut(self.address as usize);
        // SAFETY: the pages belong to this value and stay mapped until its drop.
        unsafe { slice::from_raw_parts_mut(data, self.size as usize) }
    }
}

impl Drop for SystemMemory {
    fn drop(&mut self) {
        let operation = MemoryOperation::FREE;
        // SAFETY: nothing borrows the pages any more.
        let result = unsafe {
            svc::control_memory(operation, self.address, 0, self.size, Permission::empty())
        };
        luma_module::require(result);
    }
}

/// The running process with this name. Of several ones, the one that started last.
#[doc(alias = "OpenProcessByName")]
pub fn open_process(name: &[u8]) -> Result<Handle> {
    const NOT_FOUND: ResultCode = ResultCode(-1);

    let mut ids = [0; 0x40];
    let count = svc::process_list(&mut ids)?;
    ids[..count.min(ids.len())]
        .iter()
        .rev()
        .filter_map(|&id| svc::open_process(id).ok())
        .find(|process| process_name(process.raw()).is_ok_and(|other| same_name(&other, name)))
        .ok_or(NOT_FOUND)
}

/// Compares names of up to eight bytes, which a zero byte can end.
fn same_name(a: &[u8], b: &[u8]) -> bool {
    let bytes = |name: &[u8]| {
        let mut bytes = [0; 8];
        let length = name.iter().take(8).take_while(|&&byte| byte != 0).count();
        bytes[..length].copy_from_slice(&name[..length]);
        bytes
    };
    bytes(a) == bytes(b)
}

/// The name of a process, with zero bytes at the end.
pub fn process_name(process: RawHandle) -> Result<[u8; 8]> {
    luma_svc::process_info(process, ProcessInfo::Name).map(i64::to_le_bytes)
}

/// Address and sizes of the program of a process. The three parts lie behind each other.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProgramLayout {
    pub address: u32,
    pub text_size: u32,
    pub rodata_size: u32,
    /// With the zeroed data.
    pub data_size: u32,
}

impl ProgramLayout {
    pub fn of(process: RawHandle) -> Result<Self> {
        let info = |kind| luma_svc::process_info(process, kind).map(|value| value as u32);
        Ok(Self {
            address: info(ProcessInfo::TextAddress)?,
            text_size: info(ProcessInfo::TextSize)?,
            rodata_size: info(ProcessInfo::RodataSize)?,
            data_size: info(ProcessInfo::DataSize)?,
        })
    }

    pub const fn size(&self) -> u32 {
        self.text_size
            .wrapping_add(self.rodata_size)
            .wrapping_add(self.data_size)
    }
}

/// Memory of another process that is mapped into Rosalina too.
///
/// The process can go on, so the content may change at any time.
#[derive(Debug)]
pub struct ProcessMemory {
    address: u32,
    size: u32,
}

impl ProcessMemory {
    /// Where the program of another process is mapped. Rosalina itself lies elsewhere.
    pub const PROGRAM_ADDRESS: u32 = 0x0010_0000;

    /// Maps `size` bytes from `source` in `process` to `address`, which has to be free.
    pub fn map(process: RawHandle, source: u32, size: u32, address: u32) -> Result<Self> {
        let own = RawHandle::CURRENT_PROCESS;
        let flags = MapFlags::empty();
        // SAFETY: the kernel refuses addresses that are in use, and the memory is only accessed
        // with volatile operations.
        unsafe { luma_svc::map_process_memory(own, address, process, source, size, flags) }?;
        // The kernel maps whole pages only.
        let size = size / PAGE * PAGE;
        Ok(Self { address, size })
    }

    /// Maps the whole program of `process` to [`Self::PROGRAM_ADDRESS`].
    #[doc(alias = "OperateOnProcessByName")]
    pub fn map_program(process: RawHandle) -> Result<(Self, ProgramLayout)> {
        let layout = ProgramLayout::of(process)?;
        let memory = Self::map(
            process,
            layout.address,
            layout.size(),
            Self::PROGRAM_ADDRESS,
        )?;
        Ok((memory, layout))
    }

    pub const fn address(&self) -> u32 {
        self.address
    }

    pub const fn size(&self) -> u32 {
        self.size
    }

    fn pointer<T>(&self, offset: u32) -> *mut T {
        let end = offset as usize + size_of::<T>();
        assert!(end <= self.size as usize && (offset as usize).is_multiple_of(align_of::<T>()));
        ptr::with_exposed_provenance_mut((self.address + offset) as usize)
    }

    /// # Panics
    ///
    /// Like all methods with an offset, if the range is not inside.
    pub fn read(&self, offset: u32) -> u8 {
        // SAFETY: `pointer` checks the range.
        unsafe { self.pointer::<u8>(offset).read_volatile() }
    }

    pub fn write(&self, offset: u32, value: u8) {
        // SAFETY: `pointer` checks the range.
        unsafe { self.pointer::<u8>(offset).write_volatile(value) }
    }

    /// `offset` is a multiple of four.
    pub fn read_word(&self, offset: u32) -> u32 {
        // SAFETY: `pointer` checks range and alignment.
        unsafe { self.pointer::<u32>(offset).read_volatile() }
    }

    /// `offset` is a multiple of four.
    pub fn write_word(&self, offset: u32, value: u32) {
        // SAFETY: `pointer` checks range and alignment.
        unsafe { self.pointer::<u32>(offset).write_volatile(value) }
    }

    pub fn copy_to(&self, offset: u32, bytes: &mut [u8]) {
        for (byte, offset) in bytes.iter_mut().zip(offset..) {
            *byte = self.read(offset);
        }
    }

    pub fn copy_from(&self, offset: u32, bytes: &[u8]) {
        for (&byte, offset) in bytes.iter().zip(offset..) {
            self.write(offset, byte);
        }
    }

    /// Writes a range to `file`.
    pub fn save(&self, range: Range<u32>, file: &mut LumaFile) -> Result {
        assert!(range.start <= range.end && range.end <= self.size);
        let data = ptr::with_exposed_provenance((self.address + range.start) as usize);
        let size = (range.end - range.start) as usize;
        // SAFETY: the range is mapped. The process may change it, but the slice only goes to the
        // kernel, which gives the pages to the file service. Nothing here reads them.
        file.write(unsafe { slice::from_raw_parts(data, size) })
    }

    /// Offset of the first place from `start` on that has these bytes.
    #[doc(alias = "memsearch")]
    pub fn find(&self, start: u32, bytes: &[u8]) -> Option<u32> {
        find(|offset| self.read(offset), start..self.size, bytes)
    }
}

impl Drop for ProcessMemory {
    fn drop(&mut self) {
        let own = RawHandle::CURRENT_PROCESS;
        // SAFETY: nothing keeps pointers to the range.
        let _ = unsafe { luma_svc::unmap_process_memory(own, self.address, self.size) };
    }
}

/// Lists the used address ranges of a process, one per line.
#[doc(alias = "formatMemoryMapOfProcess")]
#[derive(Clone, Copy, Debug)]
pub struct MemoryMap {
    pub process: RawHandle,
    /// The list ends before the line that may not fit in as many characters.
    pub size: usize,
}

impl Display for MemoryMap {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        let shift = svc::system_info(system_info_type::MMU, 0).unwrap_or(0) as u32;
        // The part of the address space that belongs to processes.
        let end = 1u32.checked_shl(32 - shift).unwrap_or(0);
        let is_own = self.process == RawHandle::CURRENT_PROCESS;
        write_map(f, self.size, end, |address| {
            let info = svc::query_process_memory(self.process, address).ok()?;
            let physical =
                is_own.then(|| luma_svc::physical_address(info.base_address, false).unwrap_or(0));
            Some((info, physical))
        })
    }
}

/// `query` gives the range of an address, with its physical address if that is to be shown.
fn write_map(
    f: &mut Formatter<'_>,
    size: usize,
    end: u32,
    query: impl Fn(u32) -> Option<(MemoryInfo, Option<u32>)>,
) -> fmt::Result {
    /// Longest line without and with the physical address.
    const LINE: usize = 35;
    const LINE_WITH_PHYSICAL: usize = 50;

    let (mut address, mut written) = (0, 0);
    while address < end {
        let Some((info, physical)) = query(address) else {
            break;
        };
        let longest = if physical.is_some() {
            LINE_WITH_PHYSICAL
        } else {
            LINE
        };
        if written >= size.saturating_sub(longest) {
            break;
        }
        address = info.base_address.wrapping_add(info.size);
        if info.state == MemoryState::FREE {
            continue;
        }
        write!(f, "{:08x} - {address:08x}", info.base_address)?;
        written += "00000000 - 00000000".len();
        if let Some(physical) = physical {
            write!(f, " (PA {physical:08x})")?;
            written += " (PA 00000000)".len();
        }
        let state = state_name(info.state);
        writeln!(f, " {} {state}", permission_text(info.permission))?;
        written += " rwx \n".len() + state.len();
    }
    Ok(())
}

#[doc(alias = "formatMemoryPermission")]
pub const fn permission_text(permission: Permission) -> &'static str {
    const TEXTS: [&str; 8] = ["---", "r--", "-w-", "rw-", "--x", "r-x", "-wx", "rwx"];
    if permission.bits() == Permission::DONT_CARE.bits() {
        "???"
    } else {
        TEXTS[(permission.bits() & 7) as usize]
    }
}

#[doc(alias = "formatUserMemoryState")]
pub const fn state_name(state: MemoryState) -> &'static str {
    const NAMES: [&str; 12] = [
        "Free",
        "Reserved",
        "IO",
        "Static",
        "Code",
        "Private",
        "Shared",
        "Continuous",
        "Aliased",
        "Alias",
        "AliasCode",
        "Locked",
    ];
    if (state.0 as usize) < NAMES.len() {
        NAMES[state.0 as usize]
    } else {
        "Unknown"
    }
}

fn find(read: impl Fn(u32) -> u8, range: core::ops::Range<u32>, bytes: &[u8]) -> Option<u32> {
    let last = range.end.checked_sub(bytes.len() as u32)?;
    (range.start..=last).find(|&start| {
        let mut pairs = (start..).zip(bytes);
        pairs.all(|(offset, &byte)| read(offset) == byte)
    })
}

#[cfg(test)]
mod tests {
    extern crate std;

    use std::string::ToString;

    use super::*;

    /// Two used ranges with a free one between them.
    struct Map {
        size: usize,
        has_physical: bool,
    }

    impl Display for Map {
        fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
            write_map(f, self.size, 0x2000_0000, |address| {
                let (base_address, size, state) = match address {
                    0..0x10_0000 => (0, 0x10_0000, MemoryState::FREE),
                    0x10_0000..0x12_0000 => (0x10_0000, 0x2_0000, MemoryState::CODE),
                    0x12_0000..0x800_0000 => (0x12_0000, 0x7EE_0000, MemoryState::FREE),
                    _ => (0x800_0000, 0x1800_0000, MemoryState(12)),
                };
                let info = MemoryInfo {
                    base_address,
                    size,
                    permission: Permission::READ | Permission::EXECUTE,
                    state,
                    page_flags: 0,
                };
                Some((info, self.has_physical.then_some(0x2010_0000)))
            })
        }
    }

    #[test]
    fn lists_used_memory() {
        let text = |size, has_physical| Map { size, has_physical }.to_string();
        assert_eq!(
            text(100, false),
            "00100000 - 00120000 r-x Code\n08000000 - 20000000 r-x Unknown\n"
        );
        assert_eq!(text(60, false), "00100000 - 00120000 r-x Code\n");
        assert_eq!(text(30, false), "");
        assert_eq!(
            text(90, true),
            "00100000 - 00120000 (PA 20100000) r-x Code\n"
        );
    }

    #[test]
    fn finds_bytes_up_to_the_end() {
        let data = b"abcabdabd";
        let search = |start, bytes: &[u8]| {
            find(
                |offset| data[offset as usize],
                start..data.len() as u32,
                bytes,
            )
        };
        assert_eq!(search(0, b"abd"), Some(3));
        assert_eq!(search(4, b"abd"), Some(6));
        assert_eq!(search(7, b"abd"), None);
        assert_eq!(search(0, b"abcabdabda"), None);
        assert_eq!(search(9, b""), Some(9));
    }

    #[test]
    fn names_have_eight_bytes() {
        assert!(same_name(b"hid\0\0\0\0\0", b"hid"));
        assert!(!same_name(b"hid\0\0\0\0\0", b"hidx"));
        assert!(same_name(b"abcdefgh", b"abcdefghi"));
        assert!(same_name(b"hid\0garb", b"hid"));
    }
}
