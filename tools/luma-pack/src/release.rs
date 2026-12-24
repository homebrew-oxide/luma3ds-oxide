// SPDX-License-Identifier: GPL-3.0-or-later
//! The archive that a user unpacks to the SD card.

use std::io::{Cursor, Write};

use zip::ZipWriter;
use zip::result::ZipResult;
use zip::write::SimpleFileOptions;

/// The name that Luma3DS gives to the archive. `revision` is what `git describe` says.
pub fn name(revision: &str) -> String {
    let short = revision.rsplit_once("-g").and_then(|(rest, commit)| {
        let (tag, commits) = rest.rsplit_once('-')?;
        let is_number = commits.bytes().all(|digit| digit.is_ascii_digit());
        is_number.then(|| format!("{tag}-{commit}"))
    });
    format!("Luma3DS{}.zip", short.as_deref().unwrap_or(revision))
}

/// Luma3DS adds `boot.firm` to the archive of the homebrew menu, which has the other files.
pub fn archive(menu: &[u8], certificates: &[u8], firm: &[u8]) -> ZipResult<Vec<u8>> {
    let mut archive = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default();
    for folder in ["config", "config/ssl"] {
        archive.add_directory(folder, options)?;
    }
    for (name, content) in [
        ("config/ssl/cacert.pem", certificates),
        ("boot.3dsx", menu),
        ("boot.firm", firm),
    ] {
        archive.start_file(name, options)?;
        archive.write_all(content)?;
    }
    Ok(archive.finish()?.into_inner())
}

#[cfg(test)]
mod tests {
    use std::io::Read;

    use zip::ZipArchive;

    use super::*;

    #[test]
    fn has_the_files_of_the_original() {
        /// `Luma3DSv13.5.zip`, in its order.
        const ORIGINAL: [(&str, &str); 5] = [
            ("config/", ""),
            ("config/ssl/", ""),
            ("config/ssl/cacert.pem", "certificates"),
            ("boot.3dsx", "menu"),
            ("boot.firm", "firm"),
        ];
        let archive = archive(b"menu", b"certificates", b"firm").unwrap();
        let mut archive = ZipArchive::new(Cursor::new(archive)).unwrap();
        assert_eq!(archive.len(), ORIGINAL.len());
        for (index, (name, expected)) in ORIGINAL.into_iter().enumerate() {
            let mut file = archive.by_index(index).unwrap();
            assert_eq!(file.name().unwrap(), name);
            let mut content = String::new();
            file.read_to_string(&mut content).unwrap();
            assert_eq!(content, expected);
        }
    }

    #[test]
    fn names_the_archive_after_the_revision() {
        assert_eq!(name("v13.5"), "Luma3DSv13.5.zip");
        assert_eq!(name("v13.5-12-g0123abcd"), "Luma3DSv13.5-0123abcd.zip");
        assert_eq!(name("v13.5-rc-gamma"), "Luma3DSv13.5-rc-gamma.zip");
        assert_eq!(name(""), "Luma3DS.zip");
    }
}
