// SPDX-License-Identifier: MIT OR GPL-2.0-or-later
// Copyright (C) 2016-2020 Aurora Wright, TuxSH
//! Memory of the debugged process and of the system.

use crate::Errno;
use crate::context::Session;
use crate::packet::{CONTENT_SIZE, Reply};
use crate::platform::Platform;
use crate::request::{Request, unescape};

pub(crate) const PAGE: usize = 0x1000;

/// Most bytes that fit into a packet as hexadecimal digits.
const HEX_BYTES: usize = CONTENT_SIZE / 2;

/// How many bytes of `len` belong to the same page as `address`.
fn in_page(address: u32, len: usize) -> usize {
    len.min(PAGE - address as usize % PAGE)
}

/// A range that is read from the start to the first page that is not there.
fn pages(address: u32, len: usize) -> impl Iterator<Item = (u32, core::ops::Range<usize>)> {
    let mut start = 0;
    core::iter::from_fn(move || {
        let page = address.wrapping_add(start as u32);
        let size = in_page(page, len - start);
        let range = start..start + size;
        start += size;
        (size != 0).then_some((page, range))
    })
}

impl<P: Platform> Session<'_, P> {
    #[doc(alias = "GDB_ReadTargetMemoryInPage")]
    fn read_page(&self, address: u32, buffer: &mut [u8]) -> bool {
        if address < self.platform.process_address_limit() {
            self.debug()
                .and_then(|debug| self.platform.read_memory(debug, address, buffer))
                .is_ok()
        } else {
            self.has_system_memory && self.platform.read_system_memory(address, buffer)
        }
    }

    #[doc(alias = "GDB_WriteTargetMemoryInPage")]
    fn write_page(&self, address: u32, data: &[u8]) -> bool {
        if address < self.platform.process_address_limit() {
            self.debug()
                .and_then(|debug| self.platform.write_memory(debug, address, data))
                .is_ok()
        } else {
            self.has_system_memory && self.platform.write_system_memory(address, data)
        }
    }

    /// Reads up to the first page that is not there and returns how much that was.
    #[doc(alias = "GDB_ReadTargetMemory")]
    pub fn read_memory(&self, address: u32, buffer: &mut [u8]) -> usize {
        pages(address, buffer.len())
            .take_while(|(page, range)| self.read_page(*page, &mut buffer[range.clone()]))
            .map(|(_, range)| range.len())
            .sum()
    }

    /// Writes up to the first page that is not there. Returns whether that was everything.
    #[doc(alias("GDB_WriteTargetMemory", "GDB_WriteMemory"))]
    pub fn write_memory(&self, address: u32, data: &[u8]) -> Result<(), Errno> {
        pages(address, data.len())
            .all(|(page, range)| self.write_page(page, &data[range]))
            .then_some(())
            .ok_or(Errno::Fault)
    }

    /// `m` asks for memory.
    #[doc(alias("GDB_HandleReadMemory", "GDB_SendMemory"))]
    pub fn send_memory(&mut self, request: Request<'_>) -> Reply {
        let ([address, len], _) = request.hex(b",\0")?;
        let mut buffer = [0; HEX_BYTES];
        let buffer = buffer.get_mut(..len as usize).ok_or(Errno::NoMemory)?;
        match self.read_memory(address, buffer) {
            0 => Err(Errno::Fault),
            len => self.reply_hex(b"", &buffer[..len]),
        }
    }

    /// Shows text of the process in the console of the debugger.
    pub fn print_memory(&mut self, address: u32, len: u32) {
        let mut buffer = [0; HEX_BYTES - 1];
        let mut sent = 0;
        while sent < len {
            let part = &mut buffer[..((len - sent) as usize).min(HEX_BYTES - 1)];
            let size = self.read_memory(address.wrapping_add(sent), part);
            if size == 0 {
                return;
            }
            if self.print(&part[..size]).is_err() || size != part.len() {
                return;
            }
            sent += size as u32;
        }
    }

    /// `M` writes memory.
    #[doc(alias = "GDB_HandleWriteMemory")]
    pub fn receive_memory(&mut self, request: Request<'_>) -> Reply {
        let mut data = [0; HEX_BYTES];
        let (address, len, digits) = parse_memory(request)?;
        if len.wrapping_mul(2) as usize >= digits.capacity() {
            return Err(Errno::NoMemory);
        }
        // More bytes than that are not in the packet.
        let data = data.get_mut(..len as usize).ok_or(Errno::Malformed)?;
        if digits.decode_hex(data) != data.len() {
            return Err(Errno::Malformed);
        }
        self.write_memory(address, data)?;
        self.reply_ok()
    }

    /// `X` writes memory from binary data.
    #[doc(alias = "GDB_HandleWriteMemoryRaw")]
    pub fn receive_binary_memory(&mut self, request: Request<'_>) -> Reply {
        let (address, len, content) = parse_memory(request)?;
        let len = len as usize;
        if len >= content.capacity() {
            return Err(Errno::NoMemory);
        }
        let mut data = [0; CONTENT_SIZE];
        // The size is that of the result, but the original takes only as many bytes of the packet.
        let size = unescape(content, len, &mut data);
        if size != len {
            return self.reply_hex(b"E", &[size as u8]);
        }
        self.write_memory(address, &data[..len])?;
        self.reply_ok()
    }

    /// `qSearch:memory` looks for bytes.
    #[doc(alias = "GDB_HandleQuerySearchMemory")]
    pub fn query_search(&mut self, request: Request<'_>) -> Reply {
        if !request.text().starts_with(b"memory:") {
            return Err(Errno::Malformed);
        }
        let ([address, len], rest) = request.skip(b"memory:".len()).hex(b";;")?;
        let pattern = rest.skip(1);
        // The original looks for the bytes as they are in the packet, where some are escaped.
        // Only the size is that of the real pattern.
        let data = pattern.data(self.behind);
        let pattern = &data[..unescape(pattern, data.len(), &mut [0; CONTENT_SIZE])];
        if rest.at(0) != b';' || pattern.is_empty() {
            return Err(Errno::Malformed);
        }
        match self.search(address, len, pattern) {
            Some(address) => self.reply(format_args!("1,{address:x}")),
            None => self.reply_text("0"),
        }
    }

    /// Finds `pattern` in memory. It can also start on the page after the range.
    // The buffer is too large for the stack below other commands.
    #[doc(alias = "GDB_SearchMemory")]
    #[inline(never)]
    fn search(&self, address: u32, len: u32, pattern: &[u8]) -> Option<u32> {
        /// Registers of the hardware, which can change when they are read.
        const IO: core::ops::RangeInclusive<u32> = 0x1000_0000..=0x1800_0000;

        let is_searched = address < self.platform.process_address_limit()
            || self
                .platform
                .physical_address(address)
                .is_some_and(|address| !IO.contains(&address));
        let end = address.wrapping_add(len);
        let mut buffer = [0; 2 * PAGE];
        let mut start = address;
        while start < end {
            let page = start & !(PAGE as u32 - 1);
            let read = |page, buffer: &mut [u8]| is_searched && self.read_page(page, buffer);
            let (first, second) = buffer.split_at_mut(PAGE);
            let size = if !read(page, first) {
                0
            } else if !read(page.wrapping_add(PAGE as u32), second) {
                PAGE
            } else {
                2 * PAGE
            };
            let offset = (start - page) as usize;
            let found = buffer[..size]
                .get(offset..)
                .and_then(|memory| find(memory, pattern));
            if let Some(index) = found {
                return Some(start.wrapping_add(index as u32));
            }
            start = page.checked_add(PAGE as u32)?;
        }
        None
    }
}

/// Splits `address,length:data`.
fn parse_memory(request: Request<'_>) -> Result<(u32, u32, Request<'_>), Errno> {
    let ([address, len], rest) = request.hex(b",:")?;
    if rest.at(0) != b':' {
        return Err(Errno::Malformed);
    }
    Ok((address, len, rest.skip(1)))
}

/// Index of the first `pattern` in `memory`. Skips as far as the last byte allows each time.
#[doc(alias = "memsearch")]
fn find(memory: &[u8], pattern: &[u8]) -> Option<usize> {
    let last = pattern.len() - 1;
    let mut steps = [pattern.len() as u16; 0x100];
    for (index, &byte) in pattern[..last].iter().enumerate() {
        steps[usize::from(byte)] = (last - index) as u16;
    }
    let mut start = 0;
    while let Some(window) = memory.get(start..start + pattern.len()) {
        if window == pattern {
            return Some(start);
        }
        start += usize::from(steps[usize::from(window[last])]);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_first_place() {
        assert_eq!(find(b"abcabcabd", b"abd"), Some(6));
        assert_eq!(find(b"aaaab", b"aab"), Some(2));
        assert_eq!(find(b"aaaa", b"a"), Some(0));
        assert_eq!(find(b"abc", b"abcd"), None);
        assert_eq!(find(b"abcde", b"f"), None);
    }

    #[test]
    fn splits_at_pages() {
        let mut all = pages(0xffe, 0x1004);
        assert_eq!(all.next(), Some((0xffe, 0..2)));
        assert_eq!(all.next(), Some((0x1000, 2..0x1002)));
        assert_eq!(all.next(), Some((0x2000, 0x1002..0x1004)));
        assert_eq!(all.next(), None);
        assert_eq!(pages(0x1000, 0).count(), 0);
    }
}
