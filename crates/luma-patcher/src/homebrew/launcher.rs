// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2022 Aurora Wright, TuxSH, fincs

use ctru_ipc::{Header, ResultCode};
use ctru_util::utf::utf8_to_utf16;

/// Longest path in UTF-16.
#[doc(alias = "PATH_MAX")]
const MAX_PATH_LEN: usize = 255;
/// Size of the arguments of a program.
#[doc(alias = "ARGVBUF_SIZE")]
pub const ARGUMENTS_SIZE: usize = 0x400;

const INVALID_REQUEST: ResultCode = ResultCode(0xD900_1830_u32 as i32);
const UNKNOWN_COMMAND: ResultCode = ResultCode(0xD900_182F_u32 as i32);

const DEFAULT_PATH: &[u8] = b"/boot.3dsx";

/// Knows which program starts next. The port `hb:ldr` sets it.
pub struct Launcher {
    /// UTF-16 with a zero at the end. Empty for the default.
    #[doc(alias = "hbldrTarget")]
    target: [u16; MAX_PATH_LEN + 1],
    #[doc(alias = "ldrArgvBuf")]
    arguments: [u8; ARGUMENTS_SIZE],
}

impl Launcher {
    pub const fn new() -> Self {
        Self {
            target: [0; MAX_PATH_LEN + 1],
            arguments: [0; ARGUMENTS_SIZE],
        }
    }

    pub const fn arguments(&self) -> &[u8; ARGUMENTS_SIZE] {
        &self.arguments
    }

    /// Passes the path of the next program to `open`, with the zero at its end. After that the
    /// default comes next.
    pub fn open_target<T>(&mut self, open: impl FnOnce(&[u16]) -> T) -> T {
        if self.target[0] == 0 {
            self.set_target(DEFAULT_PATH);
            self.arguments.fill(0);
            self.arguments[0] = 1;
            let name = b"sdmc:/boot.3dsx";
            self.arguments[4..][..name.len()].copy_from_slice(name);
        }
        let len = self.target.iter().position(|&unit| unit == 0);
        let result = open(&self.target[..=len.unwrap_or(MAX_PATH_LEN)]);
        self.target[0] = 0;
        result
    }

    /// Takes the path up to its first zero. A path that is not valid leaves the default.
    fn set_target(&mut self, path: &[u8]) -> Option<()> {
        self.target[0] = 0;
        let len = utf8_to_utf16(&mut self.target[..MAX_PATH_LEN], path)
            .filter(|&len| len <= MAX_PATH_LEN);
        self.target[len.unwrap_or(0)] = 0;
        len.map(|_| ())
    }

    /// Handles a request to `hb:ldr`. `words` has the command and gets the reply. `received` is
    /// the buffer for static buffers.
    #[doc(alias = "hbldrHandleCommands")]
    pub fn request(&mut self, words: &mut [u32; 64], received: &[u8; ARGUMENTS_SIZE]) {
        const SET_TARGET: u16 = 2;
        const SET_ARGUMENTS: u16 = 3;

        let header = Header(words[0]);
        let command = header.command();
        // All of the buffer counts, whatever size the program sent.
        let has_buffer =
            |id: u32| header == Header::new(command, 0, 2) && words[1] & 0x3FFF == id << 10 | 2;
        let result = match command {
            SET_TARGET if has_buffer(0) => self.set_target(received).ok_or(INVALID_REQUEST),
            SET_ARGUMENTS if has_buffer(1) => {
                self.arguments = *received;
                Ok(())
            }
            SET_TARGET | SET_ARGUMENTS => Err(INVALID_REQUEST),
            _ => Err(UNKNOWN_COMMAND),
        };
        let (command, code) = match result {
            Ok(()) => (command, ResultCode(0)),
            Err(code) => (0, code),
        };
        words[0] = Header::new(command, 1, 0).0;
        words[1] = code.0 as u32;
    }
}

impl Default for Launcher {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::string::String;
    use std::vec::Vec;

    fn request(launcher: &mut Launcher, words: [u32; 2], data: &[u8]) -> [u32; 2] {
        let mut received = [0; ARGUMENTS_SIZE];
        received[..data.len()].copy_from_slice(data);
        let mut buffer = [0; 64];
        buffer[..2].copy_from_slice(&words);
        launcher.request(&mut buffer, &received);
        [buffer[0], buffer[1]]
    }

    fn set_target(launcher: &mut Launcher, path: &str) -> [u32; 2] {
        request(launcher, [0x2_0002, 2], path.as_bytes())
    }

    fn target(launcher: &mut Launcher) -> String {
        launcher.open_target(|path| {
            let (&end, path) = path.split_last().unwrap();
            assert_eq!(end, 0);
            String::from_utf16(path).unwrap()
        })
    }

    #[test]
    fn default_program() {
        let mut launcher = Launcher::new();
        launcher.arguments = [7; ARGUMENTS_SIZE];
        assert_eq!(target(&mut launcher), "/boot.3dsx");
        let mut expected = [0; ARGUMENTS_SIZE];
        expected[..20].copy_from_slice(b"\x01\0\0\0sdmc:/boot.3dsx\0");
        assert_eq!(launcher.arguments, expected);
    }

    #[test]
    fn target_counts_once() {
        let mut launcher = Launcher::new();
        assert_eq!(
            set_target(&mut launcher, "/3ds/\u{E9}\u{1F600}.3dsx"),
            [0x2_0040, 0]
        );
        let arguments: Vec<u8> = (0..=255).cycle().take(ARGUMENTS_SIZE).collect();
        assert_eq!(
            request(&mut launcher, [0x3_0002, 0x4402], &arguments),
            [0x3_0040, 0]
        );
        assert_eq!(target(&mut launcher), "/3ds/\u{E9}\u{1F600}.3dsx");
        assert_eq!(launcher.arguments()[..], arguments);
        assert_eq!(target(&mut launcher), "/boot.3dsx");
    }

    #[test]
    fn longest_target() {
        let mut launcher = Launcher::new();
        let path = "a".repeat(255);
        assert_eq!(set_target(&mut launcher, &path), [0x2_0040, 0]);
        assert_eq!(target(&mut launcher), path);

        assert_eq!(set_target(&mut launcher, &path), [0x2_0040, 0]);
        let path = "a".repeat(256);
        assert_eq!(set_target(&mut launcher, &path), [0x40, 0xD900_1830]);
        assert_eq!(target(&mut launcher), "/boot.3dsx");
    }

    #[test]
    fn invalid_requests() {
        let mut launcher = Launcher::new();
        for (words, data, code) in [
            ([0x2_0002, 2], &b"/\xFF"[..], 0xD900_1830),
            ([0x2_0002, 0x402], b"/a", 0xD900_1830),
            ([0x2_0042, 2], b"/a", 0xD900_1830),
            ([0x3_0002, 2], b"", 0xD900_1830),
            ([0x3_0000, 0x402], b"", 0xD900_1830),
            ([0x1_0002, 2], b"", 0xD900_182F),
            ([0x4_0000, 0], b"", 0xD900_182F),
            ([0, 0], b"", 0xD900_182F),
        ] {
            assert_eq!(request(&mut launcher, words, data), [0x40, code]);
        }
        assert_eq!(launcher.arguments, [0; ARGUMENTS_SIZE]);
        assert_eq!(target(&mut launcher), "/boot.3dsx");
    }
}
