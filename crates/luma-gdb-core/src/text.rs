// SPDX-License-Identifier: MIT OR GPL-2.0-or-later
// Copyright (C) 2016-2020 Aurora Wright, TuxSH
//! Text in memory of a fixed size.

use core::fmt::{self, Write};
use core::ops::{Deref, DerefMut};

/// Bytes that are written one after the other, usually into an array.
#[derive(Clone, Debug)]
pub(crate) struct Text<T: ?Sized = [u8]> {
    len: usize,
    bytes: T,
}

impl<const SIZE: usize> Text<[u8; SIZE]> {
    pub const fn new() -> Self {
        Self {
            len: 0,
            bytes: [0; SIZE],
        }
    }
}

/// All sizes share the code of the slice.
impl<const SIZE: usize> Deref for Text<[u8; SIZE]> {
    type Target = Text;

    fn deref(&self) -> &Text {
        self
    }
}

impl<const SIZE: usize> DerefMut for Text<[u8; SIZE]> {
    fn deref_mut(&mut self) -> &mut Text {
        self
    }
}

impl Text {
    pub const fn clear(&mut self) {
        self.len = 0;
    }

    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes[..self.len]
    }

    /// Adds something that always fits.
    pub fn push(&mut self, data: &[u8]) {
        let _ = append(&mut self.bytes, &mut self.len, data);
    }

    /// Adds something that always fits.
    pub fn format(&mut self, content: fmt::Arguments<'_>) {
        let _ = self.push_whole(content);
    }

    /// Writes all of `content` or, if there is not enough room, nothing.
    #[inline(never)]
    pub fn push_whole(&mut self, content: fmt::Arguments<'_>) -> fmt::Result {
        let len = self.len;
        self.write_fmt(content).inspect_err(|_| self.len = len)
    }
}

impl Write for Text {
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
