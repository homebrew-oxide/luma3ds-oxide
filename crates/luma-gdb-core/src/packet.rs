// SPDX-License-Identifier: MIT OR GPL-2.0-or-later
// Copyright (C) 2016-2020 Aurora Wright, TuxSH
//! Packets on their way to the client, and how they come in.

use core::fmt::{self, Write};

use crate::Errno;
use crate::context::{Flags, Session};
use crate::platform::Platform;
use crate::request::{BUFFER_SIZE, Request};

/// Longest content of a packet.
pub(crate) const CONTENT_SIZE: usize = BUFFER_SIZE - 4;
const HEX_DIGITS: &[u8; 16] = b"0123456789abcdef";

/// The connection is of no use any more and has to be closed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Closed;

impl From<fmt::Error> for Closed {
    fn from(_: fmt::Error) -> Self {
        Self
    }
}

/// How many bytes went to the client.
pub(crate) type Reply = Result<usize, Closed>;

/// The last packet that was sent.
pub(crate) struct Packet {
    bytes: [u8; BUFFER_SIZE],
    len: usize,
}

impl Packet {
    pub const fn new() -> Self {
        Self {
            bytes: [0; BUFFER_SIZE],
            len: 0,
        }
    }

    /// Forgets the packet, so that it is not sent again.
    pub fn clear(&mut self) {
        self.len = 0;
    }

    fn start(&mut self) {
        self.bytes[0] = b'$';
        self.len = 1;
    }

    pub fn push(&mut self, data: &[u8]) -> fmt::Result {
        let content = &mut self.bytes[..=CONTENT_SIZE];
        let room = content[self.len..].get_mut(..data.len());
        room.ok_or(fmt::Error)?.copy_from_slice(data);
        self.len += data.len();
        Ok(())
    }

    #[doc(alias = "GDB_EncodeHex")]
    pub fn push_hex(&mut self, data: &[u8]) -> fmt::Result {
        data.iter().try_for_each(|byte| {
            let digits = [byte >> 4, byte & 0xf].map(|digit| HEX_DIGITS[usize::from(digit)]);
            self.push(&digits)
        })
    }

    fn finish(&mut self) -> &[u8] {
        let sum = checksum(&self.bytes[1..self.len]);
        let digits = [sum >> 4, sum & 0xf].map(|digit| HEX_DIGITS[usize::from(digit)]);
        self.bytes[self.len..][..3].copy_from_slice(&[b'#', digits[0], digits[1]]);
        self.len += 3;
        self.as_bytes()
    }

    fn as_bytes(&self) -> &[u8] {
        &self.bytes[..self.len]
    }
}

impl Write for Packet {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        self.push(text.as_bytes())
    }
}

/// Text for the user, which goes out as hexadecimal digits.
pub(crate) struct Output<'a>(&'a mut Packet);

impl Output<'_> {
    /// How many characters there are so far.
    pub fn len(&self) -> usize {
        (self.0.len - 1) / 2
    }

    pub fn push(&mut self, text: &[u8]) -> fmt::Result {
        // Four less than what there is room for, like in the original.
        const END: usize = 1 + CONTENT_SIZE - 4;

        if self.0.len + 2 * text.len() > END {
            return Err(fmt::Error);
        }
        self.0.push_hex(text)
    }
}

impl Write for Output<'_> {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        self.push(text.as_bytes())
    }
}

#[doc(alias = "GDB_ComputeChecksum")]
fn checksum(content: &[u8]) -> u8 {
    content.iter().fold(0, |sum, byte| sum.wrapping_add(*byte))
}

/// What a client sent.
pub(crate) enum Received {
    /// Nothing to react to.
    Nothing,
    /// Control and C were pressed.
    Break,
    /// A command with this length.
    Command(usize),
}

impl<P: Platform> Session<'_, P> {
    /// Takes the next packet into `buffer`, with a zero in place of the `#`. Only call this when
    /// there is something to read.
    #[doc(alias = "GDB_ReceivePacket")]
    pub fn receive(&mut self, buffer: &mut [u8; BUFFER_SIZE + 2]) -> Result<Received, Closed> {
        let socket = self.socket.ok_or(Closed)?;
        let platform = self.platform;
        let peek = |buffer: &mut [u8]| match platform.peek(socket, buffer) {
            Ok(0) | Err(_) => Err(Closed),
            Ok(len) => Ok(len),
        };
        let has_no_ack_mode = self.flags.contains(Flags::NO_ACK);

        let mut len = peek(&mut buffer[..BUFFER_SIZE])?;
        if buffer[0] == b'+' && !self.is_acknowledged {
            if has_no_ack_mode {
                return Err(Closed);
            }
            self.take_byte()?;
            if len == 1 {
                // The original waits for what comes next. Until then it does not report events.
                self.is_acknowledged = true;
                return Ok(Received::Nothing);
            }
            buffer.fill(0);
            len = peek(&mut buffer[..BUFFER_SIZE])?;
        }
        self.is_acknowledged = false;

        let received = match buffer[0] {
            b'-' => {
                self.take_byte()?;
                self.send_again()?;
                return Ok(Received::Nothing);
            }
            b'$' => {
                // A packet has to arrive in one piece.
                let end = buffer[..len].iter().position(|&byte| byte == b'#');
                let end = end.ok_or(Closed)?;
                let size = platform.receive(socket, &mut buffer[..end + 3]);
                let mut expected = [0];
                let digits = Request::new(&buffer[end + 1..], 2);
                if size != Ok(end + 3)
                    || digits.decode_hex(&mut expected) != 1
                    || checksum(&buffer[1..end]) != expected[0]
                {
                    if has_no_ack_mode {
                        return Err(Closed);
                    }
                    self.send_raw(b"-")?;
                    return Ok(Received::Nothing);
                }
                buffer[end] = 0;
                Received::Command(end)
            }
            0x03 => {
                self.take_byte()?;
                Received::Break
            }
            b'+' => Received::Nothing,
            _ => {
                // The original never gets past such a byte.
                self.take_byte()?;
                Received::Nothing
            }
        };

        if !has_no_ack_mode {
            self.send_raw(b"+")?;
        }
        if core::mem::take(&mut self.is_no_ack_requested) {
            self.flags |= Flags::NO_ACK;
        }
        Ok(received)
    }

    /// Drops a byte that was only looked at so far.
    fn take_byte(&self) -> Result<(), Closed> {
        let socket = self.socket.ok_or(Closed)?;
        match self.platform.receive(socket, &mut [0]) {
            Ok(1) => Ok(()),
            _ => Err(Closed),
        }
    }

    fn send_raw(&self, data: &[u8]) -> Reply {
        let socket = self.socket.ok_or(Closed)?;
        self.platform.send(socket, data).map_err(|_| Closed)
    }

    fn send_again(&self) -> Reply {
        if self.packet.len == 0 {
            return Ok(0);
        }
        self.send_raw(self.packet.as_bytes())
    }

    /// Sends a packet with the content that `write` makes.
    #[doc(alias = "GDB_SendPacket")]
    pub fn reply_with(&mut self, write: impl FnOnce(&mut Packet) -> fmt::Result) -> Reply {
        let socket = self.socket.ok_or(Closed)?;
        let platform = self.platform;
        self.packet.start();
        write(&mut self.packet)?;
        platform
            .send(socket, self.packet.finish())
            .map_err(|_| Closed)
    }

    #[doc(alias = "GDB_SendFormattedPacket")]
    pub fn reply(&mut self, content: fmt::Arguments<'_>) -> Reply {
        self.reply_with(|packet| packet.write_fmt(content))
    }

    /// Sends text for the user as hexadecimal digits.
    #[doc(alias = "GDB_SendHexPacket")]
    pub fn reply_output(&mut self, write: impl FnOnce(&mut Output<'_>) -> fmt::Result) -> Reply {
        self.reply_with(|packet| write(&mut Output(packet)))
    }

    /// Shows text in the console of the debugger, without an answer to a packet.
    #[doc(alias = "GDB_SendDebugString")]
    pub fn print(&mut self, text: &str) -> Reply {
        self.reply_with(|packet| {
            packet.push(b"O")?;
            packet.push_hex(text.as_bytes())
        })
    }

    /// Tells the client that something is not supported.
    #[doc(alias("GDB_ReplyEmpty", "GDB_HandleUnsupported"))]
    pub fn reply_empty(&mut self) -> Reply {
        self.reply(format_args!(""))
    }

    #[doc(alias = "GDB_ReplyOk")]
    pub fn reply_ok(&mut self) -> Reply {
        self.reply(format_args!("OK"))
    }

    #[doc(alias = "GDB_ReplyErrno")]
    pub fn reply_error(&mut self, error: Errno) -> Reply {
        self.reply(format_args!("E{:02x}", error as u8))
    }

    /// Answers with `OK` or the error.
    pub fn reply_result(&mut self, result: Result<(), Errno>) -> Reply {
        match result {
            Ok(()) => self.reply_ok(),
            Err(error) => self.reply_error(error),
        }
    }
}

/// Sends the part of `data` that the client asked for.
///
/// The last part starts with `l`, all others with `m`. With `ends_empty` the last part has no data.
#[doc(alias = "GDB_SendStreamData")]
pub(crate) fn send_part<P: Platform>(
    platform: &P,
    socket: Option<P::Socket>,
    packet: &mut Packet,
    data: &[u8],
    (offset, length): (usize, usize),
    ends_empty: bool,
) -> Reply {
    let rest = data.get(offset..).unwrap_or_default();
    let is_last = rest.is_empty() || (!ends_empty && length.min(CONTENT_SIZE - 1) >= rest.len());
    let part = &rest[..length.min(CONTENT_SIZE - 1).min(rest.len())];
    packet.start();
    packet.push(if is_last { b"l" } else { b"m" })?;
    packet.push(part)?;
    let socket = socket.ok_or(Closed)?;
    platform.send(socket, packet.finish()).map_err(|_| Closed)
}
