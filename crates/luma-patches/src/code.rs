// SPDX-License-Identifier: GPL-3.0-or-later
//! Access to machine code that may not be what we expect.

use crate::{PatchError, Result, find};

/// Code with checked access by offset.
pub(crate) struct Code<'a>(pub(crate) &'a mut [u8]);

impl Code<'_> {
    pub(crate) fn find(&self, pattern: &[u8]) -> Result<usize> {
        find(self.0, pattern).ok_or(PatchError)
    }

    pub(crate) fn find_from(&self, start: usize, pattern: &[u8]) -> Result<usize> {
        let rest = self.0.get(start..).ok_or(PatchError)?;
        Ok(start + find(rest, pattern).ok_or(PatchError)?)
    }

    pub(crate) fn write(&mut self, offset: usize, bytes: &[u8]) -> Result {
        self.0
            .get_mut(offset..)
            .and_then(|rest| rest.get_mut(..bytes.len()))
            .ok_or(PatchError)?
            .copy_from_slice(bytes);
        Ok(())
    }

    pub(crate) fn word(&self, offset: usize) -> Result<u32> {
        word(self.0, offset)
    }

    pub(crate) fn half(&self, offset: usize) -> Result<u16> {
        read(self.0, offset).map(u16::from_le_bytes)
    }

    pub(crate) fn set_word(&mut self, offset: usize, value: u32) -> Result {
        self.write(offset, &value.to_le_bytes())
    }

    pub(crate) fn set_half(&mut self, offset: usize, value: u16) -> Result {
        self.write(offset, &value.to_le_bytes())
    }

    /// Goes through the words from `offset` on until one fits, and returns its offset.
    pub(crate) fn seek(&self, offset: usize, fits: impl Fn(u32) -> bool) -> Result<usize> {
        self.seek_all(offset, |[word]| fits(word))
    }

    /// Like [`Self::seek`] for `N` words in a row.
    pub(crate) fn seek_all<const N: usize>(
        &self,
        mut offset: usize,
        fits: impl Fn([u32; N]) -> bool,
    ) -> Result<usize> {
        loop {
            let mut words = [0; N];
            for (index, word) in words.iter_mut().enumerate() {
                *word = self.word(offset + 4 * index)?;
            }
            if fits(words) {
                return Ok(offset);
            }
            offset += 4;
        }
    }

    /// Goes back from `offset` to the word `value`.
    pub(crate) fn seek_back(&self, mut offset: usize, value: u32) -> Result<usize> {
        while self.word(offset)? != value {
            offset = back(offset, 4)?;
        }
        Ok(offset)
    }

    /// Goes through the halfwords from `offset` on to `pair`.
    pub(crate) fn seek_halves(&self, mut offset: usize, pair: [u16; 2]) -> Result<usize> {
        while [self.half(offset)?, self.half(offset + 2)?] != pair {
            offset += 2;
        }
        Ok(offset)
    }
}

fn read<const N: usize>(data: &[u8], offset: usize) -> Result<[u8; N]> {
    let bytes = data.get(offset..).and_then(<[u8]>::first_chunk);
    bytes.copied().ok_or(PatchError)
}

pub(crate) fn word(data: &[u8], offset: usize) -> Result<u32> {
    read(data, offset).map(u32::from_le_bytes)
}

/// `offset - count`, for code that has to start before a pattern.
pub(crate) fn back(offset: usize, count: usize) -> Result<usize> {
    offset.checked_sub(count).ok_or(PatchError)
}
