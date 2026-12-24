// SPDX-License-Identifier: MIT OR GPL-2.0-or-later
// Copyright (C) 2016-2020 Aurora Wright, TuxSH
//! Text in memory of a fixed size.

use core::fmt::{self, Write};

/// Text in an array.
pub(crate) struct Text<const SIZE: usize> {
    len: usize,
    bytes: [u8; SIZE],
}

impl<const SIZE: usize> Text<SIZE> {
    pub const fn new() -> Self {
        Self {
            len: 0,
            bytes: [0; SIZE],
        }
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes[..self.len]
    }

    /// Writes all of `content` or, if there is not enough room, nothing.
    pub fn push_whole(&mut self, content: fmt::Arguments<'_>) -> fmt::Result {
        let len = self.len;
        self.write_fmt(content).inspect_err(|_| self.len = len)
    }
}

impl<const SIZE: usize> Write for Text<SIZE> {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        append(&mut self.bytes, &mut self.len, text.as_bytes())
    }
}

/// Writes `data` behind the first `len` bytes. Fails without a change if there is not enough room.
#[inline(never)]
pub(crate) fn append(bytes: &mut [u8], len: &mut usize, data: &[u8]) -> fmt::Result {
    let end = *len + data.len();
    let room = bytes.get_mut(*len..end).ok_or(fmt::Error)?;
    room.copy_from_slice(data);
    *len = end;
    Ok(())
}

/// The part of a name before the first zero.
#[inline(never)]
pub(crate) fn until_zero(name: &[u8]) -> &[u8] {
    let len = name.iter().position(|&byte| byte == 0);
    &name[..len.unwrap_or(name.len())]
}
