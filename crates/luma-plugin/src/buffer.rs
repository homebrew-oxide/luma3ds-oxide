// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! Memory that a program passes along with a command.
#![allow(unsafe_code)]

use core::fmt::{self, Display, Formatter, Write};
use core::ops::Range;
use core::ptr;

use ctru_ipc::descriptor::Rights;

const PAGE: u32 = 0x1000;

/// Memory of a program that the kernel has mapped for a command. The program can still change it.
///
/// Programs leave out the zero at the end of a text when they tell its size, so everything up to
/// the end of the last page is readable. Bytes behind that are missing instead of an error.
#[derive(Clone, Copy, Debug)]
pub struct Buffer {
    address: u32,
    end: u32,
    is_writable: bool,
}

impl Buffer {
    /// The buffer with its descriptor in the word `index` of `command`. Empty if the word is
    /// something else.
    pub fn new(command: &[u32; 64], index: usize) -> Self {
        let Range { start, end } = pages(command[index], command[index + 1]);
        let is_writable = command[index] & Rights::WRITE.bits() != 0;
        // The descriptors come from the kernel, but this makes sure of it.
        let mut pages = (start & !(PAGE - 1)..end).step_by(PAGE as usize);
        let missing = pages.find(|&page| luma_svc::physical_address(page, is_writable).is_none());
        Self {
            address: start,
            end: missing.map_or(end, |page| page.max(start)),
            is_writable,
        }
    }

    /// The part from `offset` on.
    pub fn skip(self, offset: u32) -> Self {
        Self {
            address: self.address.saturating_add(offset).min(self.end),
            ..self
        }
    }

    fn pointer(&self, offset: u32) -> Option<*mut u8> {
        let address = self.address.checked_add(offset)?;
        (address < self.end).then(|| ptr::with_exposed_provenance_mut(address as usize))
    }

    pub fn read(&self, offset: u32) -> Option<u8> {
        // SAFETY: `new` made sure that the page is mapped, and the reply that unmaps it comes
        // later. Nothing else in Rosalina uses it.
        self.pointer(offset)
            .map(|byte| unsafe { byte.read_volatile() })
    }

    /// Does nothing if the program does not allow it.
    pub fn write(&self, offset: u32, value: u8) {
        if let Some(byte) = self.pointer(offset).filter(|_| self.is_writable) {
            // SAFETY: as in `read`.
            unsafe { byte.write_volatile(value) }
        }
    }

    pub fn bytes(self) -> impl Iterator<Item = u8> {
        (0..).map_while(move |offset| self.read(offset))
    }

    /// Missing words are zero.
    pub fn words<const N: usize>(self) -> [u32; N] {
        let mut words = [0; N];
        let bytes = bytemuck::cast_slice_mut::<u32, u8>(&mut words);
        bytes
            .iter_mut()
            .zip(self.bytes())
            .for_each(|(target, byte)| *target = byte);
        words
    }
}

/// Shows the text up to the first zero, as long as the precision allows.
impl Display for Buffer {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        self.bytes()
            .take_while(|&byte| byte != 0)
            .take(f.precision().unwrap_or(usize::MAX))
            .try_for_each(|byte| f.write_char(char::from(byte)))
    }
}

/// Range of a mapped buffer up to the end of its last page.
fn pages(descriptor: u32, address: u32) -> Range<u32> {
    const IS_MAPPED_BUFFER: u32 = 1 << 3;

    let size = descriptor >> 4;
    let end = address
        .checked_add(size)
        .and_then(|end| end.checked_next_multiple_of(PAGE));
    match end {
        Some(end) if descriptor & IS_MAPPED_BUFFER != 0 && size != 0 => address..end,
        _ => address..address,
    }
}

/// Reads a function that lies in the memory of a program, from its physical address on. `None` if
/// that is no memory of programs.
pub fn physical_words(address: u32, is_new_3ds: bool) -> Option<impl Iterator<Item = u32>> {
    /// Where the kernel extension maps all physical addresses.
    const PHYSICAL: u32 = 1 << 31;
    const MEMORY: u32 = 0x2000_0000;

    let address = address & !PHYSICAL;
    let size = if is_new_3ds { 0x1000_0000 } else { 0x800_0000 };
    let is_valid = (MEMORY..MEMORY + size).contains(&address) && address.is_multiple_of(4);
    is_valid.then(|| {
        (address..MEMORY + size).step_by(4).map(|address| {
            let word = ptr::with_exposed_provenance::<u32>((address | PHYSICAL) as usize);
            // SAFETY: this range of the physical memory always exists.
            unsafe { word.read_volatile() }
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buffers_reach_to_the_end_of_their_page() {
        // Readable, five bytes.
        assert_eq!(pages(5 << 4 | 8 | 2, 0x1234), 0x1234..0x2000);
        assert_eq!(pages(0x1000 << 4 | 8 | 6, 0x1FFF), 0x1FFF..0x3000);
        assert_eq!(pages(0xDCC << 4 | 8 | 6, 0x1234), 0x1234..0x2000);
    }

    #[test]
    fn other_descriptors_are_empty() {
        // A handle, a static buffer, an empty buffer and one around the address space.
        for descriptor in [0, 5 << 14 | 2, 8 | 2, 0x1000 << 4 | 8 | 2] {
            assert!(pages(descriptor, 0xFFFF_F800).is_empty());
        }
    }
}
