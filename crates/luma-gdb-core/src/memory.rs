// SPDX-License-Identifier: MIT OR GPL-2.0-or-later
// Copyright (C) 2016-2020 Aurora Wright, TuxSH
//! Memory of the debugged process and of the system.

use core::ops::{Range, RangeInclusive};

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
fn pages(address: u32, len: usize) -> impl Iterator<Item = (u32, Range<usize>)> {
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
        const IO: RangeInclusive<u32> = 0x1000_0000..=0x1800_0000;

        let is_searched = address < self.platform.process_address_limit()
            || self
                .platform
                .physical_address(address)
                .is_some_and(|address| !IO.contains(&address));
        let end = address.wrapping_add(len);
        if !is_searched || address >= end {
            return None;
        }
        search_pages(address..end, pattern, |page, buffer| {
            self.read_page(page, buffer)
        })
    }
}

/// The original looks at two pages at a time. This finds the same places with less memory: one page
/// and what a match that starts there still needs of the next one.
fn search_pages(
    range: Range<u32>,
    pattern: &[u8],
    read: impl Fn(u32, &mut [u8]) -> bool,
) -> Option<u32> {
    let mut buffer = [0; PAGE + CONTENT_SIZE];
    let mut start = range.start;
    let mut is_behind = false;
    loop {
        let page = start & !(PAGE as u32 - 1);
        let (first, next) = buffer.split_at_mut(PAGE);
        let next = &mut next[..pattern.len() - 1];
        let is_readable = read(page, first);
        if is_readable {
            let has_next = !is_behind && read(page.wrapping_add(PAGE as u32), next);
            let size = PAGE + if has_next { next.len() } else { 0 };
            if let Some(index) = find(&buffer[(start - page) as usize..size], pattern) {
                return Some(start.wrapping_add(index as u32));
            }
        }
        start = page.checked_add(PAGE as u32)?;
        if start >= range.end {
            // Matches that are entirely on the page after the last one count as well.
            if is_behind || !is_readable {
                return None;
            }
            is_behind = true;
        }
    }
}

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
    extern crate std;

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
    fn searches_pages() {
        let mut memory = std::vec![0; 4 * PAGE];
        memory[PAGE - 1..][..3].copy_from_slice(b"abc");
        memory[3 * PAGE - 3..].copy_from_slice(&std::vec![7; PAGE + 3]);
        let search = |range: Range<u32>, pattern: &[u8], missing: u32| {
            search_pages(range, pattern, |page, buffer| {
                let start = page as usize;
                let part = memory.get(start..start + buffer.len());
                part.filter(|_| page != missing)
                    .map(|part| buffer.copy_from_slice(part))
                    .is_some()
            })
        };
        const NONE: u32 = 1;
        assert_eq!(search(0..1, b"abc", NONE), Some(0xfff));
        assert_eq!(search(0..1, b"abc", 0x1000), None);
        assert_eq!(search(0..1, b"bc", NONE), Some(0x1000));
        assert_eq!(search(0..1, b"bc", 0), None);
        assert_eq!(search(0..1, b"\x07", NONE), None);
        // Only the last of these pages may have a match that goes on behind it.
        assert_eq!(search(0..0x1001, b"\x07\x07\x07", NONE), Some(0x2ffd));
        assert_eq!(search(0..0x1001, b"\x07\x07\x07\x07", NONE), None);
        assert_eq!(search(0..0x2001, b"\x07\x07\x07\x07", NONE), Some(0x2ffd));
        assert_eq!(search(0x3ffe..0x3fff, b"\x07\x07\x07", NONE), None);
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
