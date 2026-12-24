// SPDX-License-Identifier: MIT OR GPL-2.0-or-later
// Copyright (C) 2016-2020 Aurora Wright, TuxSH
//! Text in memory of a fixed size.

use core::fmt;

/// Bytes that are written one after the other.
#[derive(Clone, Debug)]
pub(crate) struct Text<const SIZE: usize> {
    bytes: [u8; SIZE],
    len: usize,
}

impl<const SIZE: usize> Text<SIZE> {
    pub const fn new() -> Self {
        Self {
            bytes: [0; SIZE],
            len: 0,
        }
    }

    pub const fn clear(&mut self) {
        self.len = 0;
    }

    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub const fn len(&self) -> usize {
        self.len
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes[..self.len]
    }

    /// Fails without a change if there is not enough room.
    pub fn push(&mut self, data: &[u8]) -> fmt::Result {
        let room = self.bytes[self.len..].get_mut(..data.len());
        room.ok_or(fmt::Error)?.copy_from_slice(data);
        self.len += data.len();
        Ok(())
    }

    /// Writes all of `write` or, if there is not enough room, nothing.
    pub fn push_whole(&mut self, write: impl FnOnce(&mut Self) -> fmt::Result) -> fmt::Result {
        let len = self.len;
        write(self).inspect_err(|_| self.len = len)
    }
}

impl<const SIZE: usize> fmt::Write for Text<SIZE> {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        self.push(text.as_bytes())
    }
}

/// The part of a name before the first zero.
pub(crate) fn until_zero(name: &[u8]) -> &[u8] {
    name.split(|&byte| byte == 0).next().unwrap_or_default()
}
