// SPDX-License-Identifier: MIT OR GPL-2.0-or-later
// Copyright (C) 2016-2020 Aurora Wright, TuxSH
//! Requests of the process to do something on the computer of the client.
//!
//! The process passes the address of such a request to `OutputDebugString`, with zero as size.

use core::fmt::Write;

use crate::Errno;
use crate::context::Session;
use crate::packet::Reply;
use crate::platform::Platform;
use crate::request::{Base, Request};
use crate::text::until_zero;

const MAGIC: &[u8] = b"GDB\0";

const NAME: usize = 8;
const FORMAT: usize = 25;
const PARAMETERS: usize = 40;
const STRING_SIZES: usize = 104;
const RESULT: usize = 136;
const ERROR: usize = 144;
const IS_INTERRUPTED: usize = 148;
const SIZE: usize = 152;

/// Most parameters that a request has.
const MOST_PARAMETERS: usize = 8;

/// A request as it is in the memory of the process.
#[doc(alias = "PackedGdbHioRequest")]
pub(crate) struct HioRequest {
    address: u32,
    bytes: [u8; SIZE],
}

impl HioRequest {
    fn name(&self) -> &[u8] {
        until_zero(&self.bytes[NAME..FORMAT])
    }

    fn format(&self) -> &[u8] {
        until_zero(&self.bytes[FORMAT..][..MOST_PARAMETERS])
    }

    fn word(&self, offset: usize) -> u32 {
        let mut bytes = [0; 4];
        bytes.copy_from_slice(&self.bytes[offset..][..4]);
        u32::from_le_bytes(bytes)
    }

    fn set(&mut self, offset: usize, bytes: &[u8]) {
        self.bytes[offset..][..bytes.len()].copy_from_slice(bytes);
    }
}

impl<P: Platform> Session<'_, P> {
    /// Reads the request at `address` in the process. There is none if it does not look like one.
    #[doc(alias = "GDB_FetchPackedHioRequest")]
    pub fn fetch_hio(&mut self, address: u32) {
        let mut bytes = [0; SIZE];
        let is_valid = self.read_memory(address, &mut bytes) == SIZE && bytes.starts_with(MAGIC);
        self.hio = (is_valid && address != 0).then_some(HioRequest { address, bytes });
    }

    /// Passes the request on to the client.
    #[doc(alias = "GDB_SendCurrentHioRequest")]
    pub fn send_hio(&mut self) -> Reply {
        let Some(hio) = self.hio.take() else {
            return Ok(0);
        };
        let reply = self.reply_with(|packet| {
            packet.push(b"F")?;
            packet.push(hio.name())?;
            let mut string_sizes = (STRING_SIZES..).step_by(4);
            for (kind, offset) in hio.format().iter().zip((PARAMETERS..).step_by(8)) {
                let (low, high) = (hio.word(offset), hio.word(offset + 4));
                match kind {
                    b'i' | b'I' | b'p' => write!(packet, ",{low:x}")?,
                    b'l' | b'L' => {
                        write!(packet, ",{:x}", u64::from(high) << 32 | u64::from(low))?;
                    }
                    b's' => {
                        let size = string_sizes.next().map_or(0, |offset| hio.word(offset));
                        write!(packet, ",{low:x}/{size:x}")?;
                    }
                    _ => {}
                }
            }
            Ok(())
        });
        self.hio = Some(hio);
        reply
    }

    /// `F` is the answer to a request: the result and, if it failed, an error number.
    #[doc(alias = "GDB_HandleHioReply")]
    pub fn finish_hio(&mut self, request: Request<'_>) -> Reply {
        let Some(mut hio) = self.hio.take() else {
            return self.reply_error(Errno::NotPermitted);
        };
        let Some((result, error)) = parse_reply(request) else {
            self.hio = Some(hio);
            return self.reply_error(Errno::Malformed);
        };
        hio.set(RESULT, &result.to_le_bytes());
        hio.set(ERROR, &error.to_le_bytes());
        hio.set(IS_INTERRUPTED, &[0]);
        hio.set(FORMAT, &[0; MOST_PARAMETERS + 1]);
        let is_written = self.write_memory(hio.address, &hio.bytes);
        self.continue_process();
        match is_written {
            Ok(()) => Ok(0),
            Err(error) => self.reply_error(error),
        }
    }
}

fn parse_reply(request: Request<'_>) -> Option<(u64, u32)> {
    let is_negative = request.at(0) == b'-';
    let digits = match request.at(0) {
        0 | b',' => return None,
        b'-' | b'+' => request.skip(1),
        _ => request,
    };
    let ([result], rest) = digits.list(b',', b',', Base::Hex, u64::MAX)?;
    let result = if is_negative {
        result.wrapping_neg()
    } else {
        result
    };
    if rest.is_empty() {
        return Some((result, 0));
    }
    let ([error], rest) = rest.skip(1).hex(b',')?;
    // The original does not accept the flag for control and C, which would come next.
    rest.is_empty().then_some((result, error))
}
