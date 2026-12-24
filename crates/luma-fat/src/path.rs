// SPDX-License-Identifier: LicenseRef-FatFs
// Copyright (C) 2022, ChaN, all right reserved.

use crate::directory::Cursor;
use crate::disk::{Disks, Drive};
use crate::entry::Attributes;
use crate::name::NameFlags;
use crate::volume::Access;
use crate::{Error, Result};

const SEPARATORS: [char; 2] = ['/', '\\'];

/// Takes the drive off a path. Returns [`None`] if the path has none.
#[doc(alias = "get_ldnumber")]
pub(crate) fn take_drive(path: &mut &str) -> Result<Option<Drive>> {
    let Some(end) = path
        .find(|c| c < ' ' || c == ':')
        .filter(|&end| path[end..].starts_with(':'))
    else {
        return Ok(None);
    };
    let name = &path[..end];
    let drive = Drive::ALL
        .into_iter()
        .find(|&drive| match name.as_bytes() {
            [digit @ b'0'..=b'9'] => digit - b'0' == drive as u8,
            _ => name.eq_ignore_ascii_case(drive.name()),
        })
        .ok_or(Error::InvalidDrive)?;
    *path = &path[end + 1..];
    Ok(Some(drive))
}

impl<D: Disks> Access<'_, D> {
    /// Finds what a path without a drive leads to.
    ///
    /// If only the last name does not exist, the error is [`Error::NoFile`], and the cursor has the
    /// name and the directory where it belongs.
    #[doc(alias = "follow_path")]
    pub fn follow(&mut self, path: &str) -> (Cursor, Result) {
        let mut rest = path.trim_start_matches(SEPARATORS);
        let start = if rest.len() == path.len() {
            self.volume.current_directory
        } else {
            0
        };
        let mut cursor = Cursor::new(start);
        let result = self.follow_from(&mut cursor, &mut rest);
        (cursor, result)
    }

    fn follow_from(&mut self, cursor: &mut Cursor, path: &mut &str) -> Result {
        if !path.starts_with(|c| c >= ' ') {
            cursor.short.flags = NameFlags::NO_NAME;
            return self.seek_entry(cursor, 0);
        }
        loop {
            cursor.short = self.name.take_from_path(path)?;
            let flags = cursor.short.flags;
            let is_last = flags.contains(NameFlags::LAST);
            match self.find_entry(cursor) {
                Ok(()) => {}
                // The root directory has no entries with dots.
                Err(Error::NoFile) if flags.contains(NameFlags::DOTS) => {
                    if is_last {
                        cursor.short.flags = NameFlags::NO_NAME;
                        return Ok(());
                    }
                    continue;
                }
                Err(Error::NoFile) if !is_last => return Err(Error::NoPath),
                Err(error) => return Err(error),
            }
            if is_last {
                return Ok(());
            }
            if !cursor.attributes.contains(Attributes::DIRECTORY) {
                return Err(Error::NoPath);
            }
            cursor.directory = self.first_cluster(self.entry(cursor));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn takes_drives_off_paths() {
        for (path, drive, rest) in [
            ("sdmc:/luma", Some(Drive::SdCard), "/luma"),
            ("NAND:title", Some(Drive::CtrNand), "title"),
            ("1:", Some(Drive::CtrNand), ""),
            ("/luma", None, "/luma"),
            ("a\nb:", None, "a\nb:"),
        ] {
            let mut path = path;
            assert_eq!(take_drive(&mut path), Ok(drive));
            assert_eq!(path, rest);
        }
        for path in ["sdmc1:/", "2:/", ":/", "dir/a:b"] {
            assert_eq!(take_drive(&mut &path[..]), Err(Error::InvalidDrive));
        }
    }
}
