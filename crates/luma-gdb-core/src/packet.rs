// SPDX-License-Identifier: MIT OR GPL-2.0-or-later
// Copyright (C) 2016-2020 Aurora Wright, TuxSH
//! Packets on their way to the client, and how they come in.

use core::fmt::{self, Write};

use crate::Errno;
use crate::context::{Flags, Session};
use crate::platform::Platform;
use crate::request::{BUFFER_SIZE, Request};
use crate::text::{append, until_zero};

/// Longest content of a packet.
pub(crate) const CONTENT_SIZE: usize = BUFFER_SIZE - 4;
const HEX_DIGITS: &[u8; 16] = b"0123456789abcdef";

impl From<fmt::Error> for Errno {
    fn from(_: fmt::Error) -> Self {
        Self::Closed
    }
}

pub(crate) type Reply = Result<(), Errno>;

/// The last packet that was sent.
pub(crate) struct Packet {
    len: usize,
    /// Something did not fit, so this cannot be sent.
    is_too_long: bool,
    /// Text is for the user and goes out as hexadecimal digits.
    is_output: bool,
    bytes: [u8; BUFFER_SIZE],
}

impl Packet {
    pub const fn new() -> Self {
        Self {
            len: 0,
            is_too_long: false,
            is_output: false,
            bytes: [0; BUFFER_SIZE],
        }
    }

    /// Forgets the packet, so that it is not sent again.
    pub fn clear(&mut self) {
        self.len = 0;
    }

    /// Starts a new packet. Whether everything fits shows when it is sent.
    #[inline(never)]
    pub fn start(&mut self) -> &mut Self {
        self.bytes[0] = b'$';
        self.len = 1;
        self.is_too_long = false;
        self.is_output = false;
        self
    }

    /// Starts a packet with text for the user.
    pub fn start_output(&mut self) -> &mut Self {
        self.start().is_output = true;
        self
    }

    // This and the next ones return the packet, because calls in a chain take less code.
    pub fn push(&mut self, data: &[u8]) -> &mut Self {
        if append(&mut self.bytes[..=CONTENT_SIZE], &mut self.len, data).is_err() {
            self.is_too_long = true;
        }
        self
    }

    #[doc(alias = "GDB_EncodeHex")]
    #[inline(never)]
    pub fn push_hex(&mut self, data: &[u8]) -> &mut Self {
        for &byte in data {
            self.push(&hex_digits(byte));
        }
        self
    }

    /// Adds text that is for the user or not, depending on the start.
    #[inline(never)]
    pub fn push_text(&mut self, text: &[u8]) -> &mut Self {
        // Four less than what there is room for, like in the original.
        const END: usize = 1 + CONTENT_SIZE - 4;

        if !self.is_output {
            self.push(text)
        } else if self.len + 2 * text.len() > END {
            self.is_too_long = true;
            self
        } else {
            self.push_hex(text)
        }
    }

    /// Adds a name, which ends at its first zero.
    #[inline(never)]
    pub fn push_name(&mut self, name: &[u8]) -> &mut Self {
        self.push_text(until_zero(name))
    }

    /// How many characters there are for the user so far.
    pub fn output_len(&self) -> usize {
        (self.len - 1) / 2
    }

    #[inline(never)]
    pub fn format(&mut self, content: fmt::Arguments<'_>) -> &mut Self {
        // This does not fail, see `write_str`.
        let _ = self.write_fmt(content);
        self
    }

    /// Makes a packet with the part of `data` that the client asked for.
    ///
    /// The last part starts with `l`, all others with `m`. With `ends_empty` the last part has no
    /// data.
    #[doc(alias = "GDB_SendStreamData")]
    #[inline(never)]
    pub fn set_part(&mut self, data: &[u8], (offset, length): (usize, usize), ends_empty: bool) {
        let rest = data.get(offset..).unwrap_or_default();
        let length = length.min(CONTENT_SIZE - 1);
        let is_last = rest.is_empty() || (!ends_empty && length >= rest.len());
        self.start()
            .push(if is_last { b"l" } else { b"m" })
            .push(&rest[..length.min(rest.len())]);
    }

    fn finish(&mut self) {
        let [high, low] = hex_digits(checksum(&self.bytes[1..self.len]));
        self.bytes[self.len..][..3].copy_from_slice(&[b'#', high, low]);
        self.len += 3;
    }
}

impl Write for Packet {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        self.push_text(text.as_bytes());
        Ok(())
    }
}

fn hex_digits(byte: u8) -> [u8; 2] {
    [byte >> 4, byte & 0xf].map(|digit| HEX_DIGITS[usize::from(digit)])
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
    pub fn receive(&mut self, buffer: &mut [u8; BUFFER_SIZE + 2]) -> Result<Received, Errno> {
        let socket = self.socket.ok_or(Errno::Closed)?;
        let platform = self.platform;
        let peek = |buffer: &mut [u8]| match platform.peek(socket, buffer) {
            Ok(0) | Err(_) => Err(Errno::Closed),
            Ok(len) => Ok(len),
        };
        let has_no_ack_mode = self.flags.contains(Flags::NO_ACK);

        let mut len = peek(&mut buffer[..BUFFER_SIZE])?;
        if buffer[0] == b'+' && !self.is_acknowledged {
            if has_no_ack_mode {
                return Err(Errno::Closed);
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
                let end = end.ok_or(Errno::Closed)?;
                let size = platform.receive(socket, &mut buffer[..end + 3]);
                let mut expected = [0];
                let digits = Request::new(&buffer[end + 1..]);
                if size != Ok(end + 3)
                    || digits.decode_hex(&mut expected) != 1
                    || checksum(&buffer[1..end]) != expected[0]
                {
                    if has_no_ack_mode {
                        return Err(Errno::Closed);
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
    fn take_byte(&self) -> Reply {
        let socket = self.socket.ok_or(Errno::Closed)?;
        match self.platform.receive(socket, &mut [0]) {
            Ok(1) => Ok(()),
            _ => Err(Errno::Closed),
        }
    }

    fn send_raw(&self, data: &[u8]) -> Reply {
        let socket = self.socket.ok_or(Errno::Closed)?;
        match self.platform.send(socket, data) {
            Ok(_) => Ok(()),
            Err(_) => Err(Errno::Closed),
        }
    }

    fn send_again(&self) -> Reply {
        match &self.packet.bytes[..self.packet.len] {
            [] => Ok(()),
            packet => self.send_raw(packet),
        }
    }

    /// Sends the packet that was made.
    #[doc(alias = "GDB_SendPacket")]
    #[inline(never)]
    pub fn send_packet(&mut self) -> Reply {
        if self.packet.is_too_long {
            return Err(Errno::Closed);
        }
        self.packet.finish();
        self.send_again()
    }

    #[doc(alias = "GDB_SendFormattedPacket")]
    #[inline(never)]
    pub fn reply(&mut self, content: fmt::Arguments<'_>) -> Reply {
        self.packet.start().format(content);
        self.send_packet()
    }

    /// Sends bytes as hexadecimal digits after `start`.
    #[inline(never)]
    pub fn reply_hex(&mut self, start: &[u8], data: &[u8]) -> Reply {
        self.packet.start().push(start).push_hex(data);
        self.send_packet()
    }

    pub fn reply_text(&mut self, text: &str) -> Reply {
        self.reply_hex(text.as_bytes(), b"")
    }

    /// Sends text for the user as hexadecimal digits.
    #[doc(alias = "GDB_SendHexPacket")]
    #[inline(never)]
    pub fn reply_output(&mut self, content: fmt::Arguments<'_>) -> Reply {
        self.packet.start_output().format(content);
        self.send_packet()
    }

    /// Shows text in the console of the debugger, without an answer to a packet.
    #[doc(alias = "GDB_SendDebugString")]
    pub fn print(&mut self, text: &[u8]) -> Reply {
        self.reply_hex(b"O", text)
    }

    /// Tells the client that something is not supported.
    #[doc(alias("GDB_ReplyEmpty", "GDB_HandleUnsupported"))]
    pub fn reply_empty(&mut self) -> Reply {
        self.reply_text("")
    }

    #[doc(alias = "GDB_ReplyOk")]
    pub fn reply_ok(&mut self) -> Reply {
        self.reply_text("OK")
    }

    #[doc(alias = "GDB_ReplyErrno")]
    pub fn reply_error(&mut self, error: Errno) -> Reply {
        self.reply_hex(b"E", &[error as u8])
    }
}
