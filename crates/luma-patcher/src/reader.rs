// SPDX-License-Identifier: MIT
// Copyright (c) 2016 Yifan Lu
// Copyright (c) 2016-2020 AuroraWright, TuxSH

use crate::File;

const SECTOR_SIZE: usize = 0x200;
const BUFFER_SIZE: usize = 2 * SECTOR_SIZE;

/// Space for a part of a patch file. The file system is slow when the target of a read is not aligned.
#[repr(align(32))]
pub struct Buffer([u8; BUFFER_SIZE]);

impl Buffer {
    pub const fn new() -> Self {
        Self([0; BUFFER_SIZE])
    }
}

impl Default for Buffer {
    fn default() -> Self {
        Self::new()
    }
}

/// Reads a file from the start to the end in small pieces.
///
/// Small requests are slow too, and those that start inside of a sector. So this one only asks for
/// whole sectors.
#[doc(alias("PatchFileReader", "patchFileReaderFill"))]
pub(crate) struct Reader<'a, F> {
    file: &'a F,
    offset: u64,
    buffer: &'a mut Buffer,
    next: usize,
    len: usize,
    at_end: bool,
}

impl<'a, F: File> Reader<'a, F> {
    pub fn new(file: &'a F, buffer: &'a mut Buffer) -> Self {
        Self {
            file,
            offset: 0,
            buffer,
            next: 0,
            len: 0,
            at_end: false,
        }
    }

    /// Fills `out`, or fails if the file ends before.
    #[doc(alias = "patchFileRead")]
    pub fn read(&mut self, mut out: &mut [u8]) -> Option<()> {
        while !out.is_empty() {
            if self.next == self.len {
                let direct = out.len() & !(SECTOR_SIZE - 1);
                if !self.at_end && direct != 0 && out.as_ptr().addr().is_multiple_of(4) {
                    let (sectors, rest) = out.split_at_mut(direct);
                    self.file.read_exact(self.offset, sectors)?;
                    self.offset += direct as u64;
                    out = rest;
                    continue;
                }
                self.fill()?;
            }
            let count = out.len().min(self.len - self.next);
            let (target, rest) = out.split_at_mut(count);
            target.copy_from_slice(&self.buffer.0[self.next..][..count]);
            self.next += count;
            out = rest;
        }
        Some(())
    }

    pub fn byte(&mut self) -> Option<u8> {
        if self.next == self.len {
            self.fill()?;
        }
        self.next += 1;
        Some(self.buffer.0[self.next - 1])
    }

    pub fn array<const N: usize>(&mut self) -> Option<[u8; N]> {
        let mut bytes = [0; N];
        self.read(&mut bytes)?;
        Some(bytes)
    }

    fn fill(&mut self) -> Option<()> {
        self.next = 0;
        self.len = 0;
        if self.at_end {
            return None;
        }
        self.len = self.file.read_all(self.offset, &mut self.buffer.0).ok()?;
        self.offset += self.len as u64;
        self.at_end = self.len != BUFFER_SIZE;
        (self.len != 0).then_some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::MemoryFile;
    use std::vec::Vec;

    #[test]
    fn reads_every_byte_once() {
        let bytes: Vec<u8> = (0..5000u32).map(|index| ((index * 7) >> 3) as u8).collect();
        for sizes in [
            &[1, 5000 - 1][..],
            &[1023, 2, 2000, 1975],
            &[5000],
            &[7; 714],
        ] {
            let file = MemoryFile::new(&bytes);
            let mut buffer = Buffer::new();
            let mut reader = Reader::new(&file, &mut buffer);
            let mut position = 0;
            for &size in sizes {
                let mut out = std::vec![0; size];
                assert_eq!(reader.read(&mut out), Some(()));
                assert_eq!(out, bytes[position..position + size]);
                position += size;
            }
            let left = bytes.len() - position;
            assert_eq!(reader.read(&mut std::vec![0; left + 1]), None);
        }
    }
}
