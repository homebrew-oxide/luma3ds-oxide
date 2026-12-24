// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2020 Aurora Wright, TuxSH
//! Memory that belongs to no process: registers, all physical memory and the kernel.
//!
//! The user of the debugger has to ask for it and is responsible for what a write does.
#![allow(unsafe_code)]

use core::ops::Range;
use core::ptr;

/// The kernel extension maps the physical memory here for all programs, without a cache.
const PHYSICAL: Range<u32> = 0x8000_0000..0xB000_0000;

/// Reads a range that is inside of one page. Returns whether it exists.
#[doc(alias = "GDB_ReadTargetMemoryInPage")]
pub fn read(address: u32, buffer: &mut [u8]) -> bool {
    let size = buffer.len();
    if PHYSICAL.contains(&address) {
        let source = ptr::with_exposed_provenance(address as usize);
        // SAFETY: the whole page is mapped, and the buffer has room for the range.
        unsafe { copy_from_system(source, buffer.as_mut_ptr(), size) };
        return true;
    }
    if luma_svc::physical_address(address, false).is_none() {
        return false;
    }
    let buffer = buffer.as_mut_ptr().expose_provenance() as u32;
    // SAFETY: the whole page is mapped, and the buffer has room for the range. The function
    // neither panics nor uses the FPU, and needs little of the stack.
    unsafe { luma_svc::run_in_kernel(read_in_kernel, [address, buffer, size as u32]) };
    true
}

/// Writes a range that is inside of one page. Returns whether that is possible.
#[doc(alias = "GDB_WriteTargetMemoryInPage")]
pub fn write(address: u32, data: &[u8]) -> bool {
    let size = data.len();
    if PHYSICAL.contains(&address) {
        let target = ptr::with_exposed_provenance_mut(address as usize);
        // SAFETY: the page is mapped and writable. What the range means is up to the user.
        unsafe { copy_to_system(target, data.as_ptr(), size) };
        return true;
    }
    if luma_svc::physical_address(address, true).is_none() {
        return false;
    }
    let data = data.as_ptr().expose_provenance() as u32;
    // SAFETY: the kernel can write to the page. What the range means is up to the user. The
    // function neither panics nor uses the FPU, and needs little of the stack.
    unsafe { luma_svc::run_in_kernel(write_in_kernel, [address, data, size as u32]) };
    true
}

/// # Safety
///
/// Like [`copy_from_system`], in supervisor mode.
unsafe extern "C" fn read_in_kernel(address: u32, buffer: u32, size: u32) -> u32 {
    disable_interrupts();
    let source = ptr::with_exposed_provenance(address as usize);
    let buffer = ptr::with_exposed_provenance_mut(buffer as usize);
    // SAFETY: forwarded to the caller.
    unsafe { copy_from_system(source, buffer, size as usize) };
    0
}

/// # Safety
///
/// Like [`copy_to_system`], in supervisor mode.
unsafe extern "C" fn write_in_kernel(address: u32, data: u32, size: u32) -> u32 {
    disable_interrupts();
    let target = ptr::with_exposed_provenance_mut(address as usize);
    let data = ptr::with_exposed_provenance(data as usize);
    // SAFETY: forwarded to the caller.
    unsafe { copy_to_system(target, data, size as usize) };
    0
}

/// Keeps other threads from changing the range during the copy. The end of the supervisor call
/// turns the interrupts on again.
#[doc(alias = "k_memcpy_no_interrupt")]
fn disable_interrupts() {
    #[cfg(target_arch = "arm")]
    // SAFETY: only code in supervisor mode gets here, and nothing in it waits for an interrupt.
    unsafe {
        core::arch::asm!("cpsid aif", options(nostack, preserves_flags));
    }
}

/// Bytes of the widest access that a pointer is aligned to. Registers do not take all widths.
fn width(address: usize) -> usize {
    1 << address.trailing_zeros().min(2)
}

/// Copies `left` bytes. Each access is as wide as `source` allows, so the last one can read more
/// than that.
///
/// # Safety
///
/// Both ranges must be valid, the first one up to the next multiple of four.
unsafe fn copy_from_system(mut source: *const u8, mut buffer: *mut u8, mut left: usize) {
    while left != 0 {
        let width = width(source.addr());
        let count = width.min(left);
        // SAFETY: `width` checks the alignment, and the caller vouches for the ranges.
        unsafe {
            let value = match width {
                4 => source.cast::<u32>().read_volatile(),
                2 => source.cast::<u16>().read_volatile().into(),
                _ => source.read_volatile().into(),
            };
            ptr::copy_nonoverlapping(value.to_le_bytes().as_ptr(), buffer, count);
        }
        source = source.wrapping_add(count);
        buffer = buffer.wrapping_add(count);
        left -= count;
    }
}

/// Copies `left` bytes with accesses that are as wide as `target` and the size allow.
///
/// # Safety
///
/// Both ranges must be valid, and nothing else may use the second one.
unsafe fn copy_to_system(mut target: *mut u8, mut data: *const u8, mut left: usize) {
    while left != 0 {
        let count = width(target.addr()).min(if left < 4 { width(left) } else { 4 });
        // SAFETY: `width` checks the alignment, and the caller vouches for the ranges.
        unsafe {
            match count {
                4 => target
                    .cast::<u32>()
                    .write_volatile(data.cast::<u32>().read_unaligned()),
                2 => target
                    .cast::<u16>()
                    .write_volatile(data.cast::<u16>().read_unaligned()),
                _ => target.write_volatile(data.read()),
            }
        }
        target = target.wrapping_add(count);
        data = data.wrapping_add(count);
        left -= count;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[repr(align(4))]
    struct Memory([u8; 24]);

    #[test]
    fn copies_exactly_the_range() {
        let source = Memory(core::array::from_fn(|index| index as u8 + 1));
        for start in 0..8 {
            for size in 0..=12 {
                for shift in 0..4 {
                    let bytes = &source.0[start..start + size];

                    let mut buffer = Memory([0; 24]);
                    let target = buffer.0[shift..].as_mut_ptr();
                    // SAFETY: both arrays are longer than the range and its rest.
                    unsafe { copy_from_system(bytes.as_ptr(), target, size) };
                    let mut expected = [0; 24];
                    expected[shift..shift + size].copy_from_slice(bytes);
                    assert_eq!(buffer.0, expected, "read {start} {size} {shift}");

                    let mut memory = Memory([0; 24]);
                    let target = memory.0[shift..].as_mut_ptr();
                    // SAFETY: as above.
                    unsafe { copy_to_system(target, bytes.as_ptr(), size) };
                    assert_eq!(memory.0, expected, "write {start} {size} {shift}");
                }
            }
        }
    }
}
