// SPDX-License-Identifier: MIT OR GPL-2.0-or-later
// Copyright (C) 2016-2020 Aurora Wright, TuxSH
//! Files on the SD card, which the client can read and write.

use ctru_services::fs::OpenFlags;
use ctru_sys::ResultCode;
use ctru_util::utf::utf8_to_utf16;

use crate::Errno;
use crate::context::Session;
use crate::packet::{CONTENT_SIZE, Reply};
use crate::platform::Platform;
use crate::request::{Request, unescape};

/// Most files that a client can have open.
#[doc(alias = "MAX_TIO_OPEN_FILE")]
const FILES: usize = 32;
/// The first numbers are taken by the standard streams.
const FIRST_FILE: usize = 3;

/// Paths have to be shorter than this.
#[doc(alias = "PATH_MAX")]
const PATH_SIZE: usize = 255;

/// Error numbers of the file protocol, which are not those of newlib.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
enum FileError {
    NotFound = 2,
    BadFile = 9,
    Exists = 17,
    Invalid = 22,
    TooManyFiles = 24,
    NoSpace = 28,
    NameTooLong = 91,
    Unknown = 9999,
}

impl From<ResultCode> for FileError {
    #[doc(alias = "GDB_TioConvertResult")]
    fn from(code: ResultCode) -> Self {
        match code.0 as u32 {
            0x0820_44be => Self::Exists,
            0x0860_44d2 => Self::NoSpace,
            0xc880_4478 | 0xc920_44fa => Self::NotFound,
            0xe0e0_46be => Self::Invalid,
            0xe0e0_46bf => Self::NameTooLong,
            _ => Self::Unknown,
        }
    }
}

/// How a client opens a file.
mod open_mode {
    pub const ACCESS: u32 = 0x3;
    pub const READ_ONLY: u32 = 0x0;
    pub const WRITE_ONLY: u32 = 0x1;
    pub const READ_WRITE: u32 = 0x2;
    pub const APPEND: u32 = 0x8;
    pub const CREATE: u32 = 0x200;
    pub const TRUNCATE: u32 = 0x400;
    pub const EXCLUSIVE: u32 = 0x800;
}

/// The files that a client has open.
pub(crate) struct Files<F> {
    open: [Option<F>; FILES],
    /// How many were opened. Like in the original, closed ones count as well.
    #[doc(alias = "numOpenTioFiles")]
    count: usize,
}

impl<F> Files<F> {
    pub const fn new() -> Self {
        Self {
            open: [const { None }; FILES],
            count: 0,
        }
    }

    pub fn close_all(&mut self) {
        self.open.fill_with(|| None);
        self.count = 0;
    }

    #[doc(alias = "GDB_TioConvertFd")]
    fn slot(&mut self, number: u32) -> Option<&mut Option<F>> {
        let index = (number as usize).checked_sub(FIRST_FILE)?;
        self.open.get_mut(index).filter(|file| file.is_some())
    }

    fn get(&mut self, number: u32) -> Result<&F, FileError> {
        let file = self.slot(number).and_then(|file| file.as_ref());
        file.ok_or(FileError::BadFile)
    }

    /// Returns the number of the file.
    #[doc(alias = "GDB_TioRegisterFile")]
    fn add(&mut self, file: F) -> Result<usize, FileError> {
        let index = self.open.iter().position(Option::is_none);
        let index = index.ok_or(FileError::TooManyFiles)?;
        self.open[index] = Some(file);
        self.count += 1;
        Ok(index + FIRST_FILE)
    }
}

/// A path for the system, with a zero at the end.
#[derive(Debug, PartialEq, Eq)]
struct FilePath([u16; PATH_SIZE + 1]);

impl FilePath {
    /// Decodes the hexadecimal digits of a path.
    #[doc(alias = "GDB_MakeUtf16Path")]
    fn parse(digits: &[u8]) -> Result<Self, FileError> {
        if !digits.len().is_multiple_of(2) {
            return Err(FileError::Invalid);
        }
        let mut bytes = [0; PATH_SIZE];
        // The original writes behind the end of its buffer here.
        let bytes = bytes
            .get_mut(..digits.len() / 2)
            .ok_or(FileError::NameTooLong)?;
        let size = Request::new(digits, digits.len()).decode_hex(bytes);
        let mut path = [0; PATH_SIZE + 1];
        let units = utf8_to_utf16(&mut path[..PATH_SIZE], &bytes[..size]);
        if units.ok_or(FileError::Invalid)? >= PATH_SIZE {
            return Err(FileError::NameTooLong);
        }
        Ok(Self(path))
    }
}

impl<P: Platform> Session<'_, P> {
    /// `vFile` does something with a file.
    #[doc(alias = "GDB_HandleVerboseFile")]
    pub fn handle_file(&mut self, request: Request<'_>) -> Reply {
        let (operation, Some(request)) = request.split(|byte| byte == b':') else {
            return self.reply_error(Errno::Malformed);
        };
        match operation {
            b"open" => self.open_file(request),
            b"close" => self.close_file(request),
            b"pread" => self.read_file(request),
            b"pwrite" => self.write_file(request),
            b"fstat" => self.describe_file(request),
            b"unlink" => self.delete_file(request),
            b"readlink" if request.is_empty() => self.reply_error(Errno::Malformed),
            // There are no links.
            b"readlink" => self.reply(format_args!("F0;")),
            b"setfs" => match request.hex::<1>(0) {
                // All processes see the same files.
                Some(_) => self.reply_done(Ok(())),
                None => self.reply_error(Errno::Malformed),
            },
            _ => self.reply_empty(),
        }
    }

    #[doc(alias = "GDB_TioReplyErrno")]
    fn reply_file_error(&mut self, error: FileError) -> Reply {
        self.reply(format_args!("F-1,{:x}", error as u32))
    }

    fn reply_number(&mut self, result: Result<usize, FileError>) -> Reply {
        match result {
            Ok(number) => self.reply(format_args!("F{number:x}")),
            Err(error) => self.reply_file_error(error),
        }
    }

    fn reply_done(&mut self, result: Result<(), FileError>) -> Reply {
        self.reply_number(result.map(|()| 0))
    }

    #[doc(alias = "GDB_HandleTioOpen")]
    fn open_file(&mut self, request: Request<'_>) -> Reply {
        let (path, Some(rest)) = request.split(|byte| byte == b',') else {
            return self.reply_error(Errno::Malformed);
        };
        // There are no permissions to set for new files.
        let Some(([mode, _permissions], _)) = rest.hex(0) else {
            return self.reply_error(Errno::Malformed);
        };
        let file = self.open_path(path, mode);
        self.reply_number(file)
    }

    fn open_path(&mut self, path: &[u8], mode: u32) -> Result<usize, FileError> {
        let has = |flag| mode & flag != 0;

        if self.files.count >= FILES {
            return Err(FileError::TooManyFiles);
        }
        let FilePath(path) = FilePath::parse(path)?;
        let access = mode & open_mode::ACCESS;
        let mut flags = match access {
            open_mode::READ_ONLY if !has(open_mode::APPEND) => OpenFlags::READ,
            open_mode::WRITE_ONLY => OpenFlags::WRITE,
            open_mode::READ_WRITE => OpenFlags::READ | OpenFlags::WRITE,
            _ => return Err(FileError::Invalid),
        };
        flags.set(OpenFlags::CREATE, has(open_mode::CREATE));

        let platform = self.platform;
        if has(open_mode::CREATE) && has(open_mode::EXCLUSIVE) {
            platform.create_file(&path)?;
        }
        let file = platform.open_file(&path, flags)?;
        if access != open_mode::READ_ONLY && has(open_mode::TRUNCATE) {
            platform.set_file_size(&file, 0)?;
        }
        self.files.add(file)
    }

    #[doc(alias = "GDB_HandleTioClose")]
    fn close_file(&mut self, request: Request<'_>) -> Reply {
        let Some(([number], _)) = request.hex(0) else {
            return self.reply_error(Errno::Malformed);
        };
        let file = self.files.slot(number).and_then(Option::take);
        let result = file
            .ok_or(FileError::BadFile)
            .and_then(|file| Ok(self.platform.close_file(file)?));
        self.reply_done(result)
    }

    #[doc(alias = "GDB_HandleTioRead")]
    fn read_file(&mut self, request: Request<'_>) -> Reply {
        /// Digits of the size, with a letter and a separator around them.
        const HEADER: usize = 10;
        const MOST: usize = CONTENT_SIZE - 4 - HEADER;

        let Some(([number, size, offset], _)) = request.hex(0) else {
            return self.reply_error(Errno::Malformed);
        };
        let platform = self.platform;
        let mut buffer = [0; MOST];
        let result = self.files.get(number).and_then(|file| {
            let buffer = &mut buffer[..(size as usize).min(MOST)];
            read_fully(buffer, offset.into(), |offset, buffer| {
                platform.read_file(file, offset, buffer)
            })
        });
        let data = match result {
            Ok(size) => &buffer[..size],
            Err(error) => return self.reply_file_error(error),
        };
        let size = escaped_part(data);
        self.reply_with(|packet| {
            core::fmt::Write::write_fmt(packet, format_args!("F{size:08x};"))?;
            data[..size].iter().try_for_each(|&byte| {
                if is_special(byte) {
                    packet.push(&[b'}', byte ^ 0x20])
                } else {
                    packet.push(&[byte])
                }
            })
        })
    }

    #[doc(alias = "GDB_HandleTioWrite")]
    fn write_file(&mut self, request: Request<'_>) -> Reply {
        let Some(([number, offset], rest)) = request.hex(b',') else {
            return self.reply_error(Errno::Malformed);
        };
        if rest.is_empty() {
            return self.reply_error(Errno::Malformed);
        }
        let content = rest.skip(1);
        let mut data = [0; CONTENT_SIZE];
        let size = unescape(content, content.data().len(), &mut data);

        let platform = self.platform;
        let result = self.files.get(number).and_then(|file| {
            write_fully(&data[..size], offset.into(), |offset, data| {
                platform.write_file(file, offset, data)
            })
        });
        self.reply_number(result)
    }

    /// Checks whether there is such a file or directory.
    ///
    /// The original wants to send its size as well, but the result always has the same content.
    #[doc(alias = "GDB_HandleTioStat")]
    fn describe_file(&mut self, request: Request<'_>) -> Reply {
        const DESCRIPTION: usize = 64;

        if request.is_empty() {
            return self.reply_error(Errno::Malformed);
        }
        let platform = self.platform;
        let result = FilePath::parse(request.text()).and_then(|FilePath(path)| {
            match platform.open_file(&path, OpenFlags::READ) {
                Ok(file) => platform.file_size(&file).map(drop),
                Err(_) => platform.open_directory(&path),
            }
            .map_err(FileError::from)
        });
        match result {
            Ok(()) => self.reply_with(|packet| {
                let mut content = b"F0;".iter().cycle().take(3 + DESCRIPTION);
                content.try_for_each(|&byte| packet.push(&[byte]))
            }),
            Err(error) => self.reply_file_error(error),
        }
    }

    #[doc(alias = "GDB_HandleTioUnlink")]
    fn delete_file(&mut self, request: Request<'_>) -> Reply {
        if request.is_empty() {
            return self.reply_error(Errno::Malformed);
        }
        let result = FilePath::parse(request.text())
            .and_then(|FilePath(path)| Ok(self.platform.delete_file(&path)?));
        self.reply_done(result)
    }
}

#[doc(alias = "IFile_Read")]
fn read_fully(
    buffer: &mut [u8],
    offset: u64,
    read: impl Fn(u64, &mut [u8]) -> ctru_sys::Result<usize>,
) -> Result<usize, FileError> {
    let mut done = 0;
    while done < buffer.len() {
        match read(offset.wrapping_add(done as u64), &mut buffer[done..])? {
            0 => break,
            size => done += size,
        }
    }
    Ok(done.min(buffer.len()))
}

#[doc(alias = "IFile_Write")]
fn write_fully(
    data: &[u8],
    offset: u64,
    write: impl Fn(u64, &[u8]) -> ctru_sys::Result<usize>,
) -> Result<usize, FileError> {
    let mut done = 0;
    while done < data.len() {
        match write(offset.wrapping_add(done as u64), &data[done..])? {
            0 => break,
            size => done += size,
        }
    }
    Ok(done)
}

const fn is_special(byte: u8) -> bool {
    matches!(byte, b'$' | b'#' | b'}' | b'*')
}

/// How many bytes of `data` are sent. Like in the original, their escaped form is not larger than
/// all of `data`.
#[doc(alias = "GDB_EscapeBinaryData")]
fn escaped_part(data: &[u8]) -> usize {
    let mut size = 0;
    data.iter()
        .take_while(|&&byte| {
            size += if is_special(byte) { 2 } else { 1 };
            size <= data.len()
        })
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths() {
        let path = |digits: &[u8]| FilePath::parse(digits).map(|path| path.0);
        let long = b"66".repeat(PATH_SIZE + 1);
        let expected: &[u16] = &[b'/'.into(), b'a'.into(), 0xe4, 0];
        assert!(path(b"2f61c3a4").unwrap().starts_with(expected));
        assert_eq!(path(b"2f6"), Err(FileError::Invalid));
        assert_eq!(path(b"ff"), Err(FileError::Invalid));
        let longest = path(&long[4..]).unwrap();
        assert!(longest.ends_with(&[0x66, 0, 0]));
        assert_eq!(path(&long[2..]), Err(FileError::NameTooLong));
        assert_eq!(path(&long), Err(FileError::NameTooLong));
    }

    #[test]
    fn escaped_data_gets_no_longer() {
        assert_eq!(escaped_part(b"abc"), 3);
        assert_eq!(escaped_part(b"a#c"), 2);
        assert_eq!(escaped_part(b"#"), 0);
        assert_eq!(escaped_part(b"###a"), 2);
        assert_eq!(escaped_part(b""), 0);
    }
}
