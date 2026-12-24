// SPDX-License-Identifier: MIT
// Copyright (c) 2016 Yifan Lu
// Copyright (c) 2016-2020 AuroraWright, TuxSH

use core::ffi::CStr;

use bytemuck::bytes_of_mut;
use ctru_services::exheader::{CodeSetInfo, ExHeader, Info};
use ctru_services::fs::ArchiveId;
use luma_config::{BootOptions, MultiOptions, Options};

use crate::image::Image;
use crate::layered_fs::{self, Addresses};
use crate::path::{TitlePath, is_application, is_system_module};
use crate::reader::Buffer;
use crate::{File, Locale, System, bps, ips, titles, ups};

/// What the user chose and what the console is.
#[derive(Clone, Copy, Debug)]
pub struct Settings {
    pub options: Options,
    pub multi_options: MultiOptions,
    pub boot_options: BootOptions,
    pub is_new_3ds: bool,
    /// The archive that has the folder of Luma3DS.
    #[doc(alias = "isSdMode")]
    pub archive: ArchiveId,
    #[doc(alias = "isLumaWithKext")]
    pub has_kernel_extension: bool,
}

impl Settings {
    /// Whether the user can replace the code and the header of a title.
    fn replaces_programs(&self, title: u64) -> bool {
        let modules = Options::GAME_PATCHING | Options::EXTERNAL_FIRMWARE_AND_MODULES;
        let needed = if is_system_module(title) {
            modules
        } else {
            Options::GAME_PATCHING
        };
        self.options.contains(needed)
    }

    /// Number of the EmuNAND that the console runs from.
    pub(crate) fn emunand(&self) -> Option<u32> {
        let boot_options = self.boot_options;
        boot_options
            .is_emunand()
            .then(|| boot_options.emunand_index())
    }
}

/// The program that a [`Patcher`] works on.
#[derive(Clone, Copy, Debug)]
pub struct Program<'a> {
    pub title: u64,
    pub sections: &'a CodeSetInfo,
    /// Size of the part of the image that comes from the file.
    pub size: usize,
}

/// Why a program must not start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The program is not the one that a patch is for, or a file does not fit it.
    Mismatch,
    /// The BPS patch is damaged or for another version of the program.
    Bps,
}

/// Patches programs before they start.
pub struct Patcher<'a> {
    settings: Settings,
    /// Whether the next application starts without the files of the user.
    #[doc(alias = "nextGamePatchDisabled")]
    pub skips_next_application: bool,
    has_secure_info_c: bool,
    buffer: &'a mut Buffer,
}

impl<'a> Patcher<'a> {
    pub const fn new(settings: Settings, buffer: &'a mut Buffer) -> Self {
        Self {
            settings,
            skips_next_application: false,
            has_secure_info_c: false,
            buffer,
        }
    }

    pub const fn settings(&self) -> &Settings {
        &self.settings
    }

    /// Reads the extended header that the user has for a title, if any. The title keeps its ID.
    #[doc(alias = "loadTitleExheaderInfo")]
    pub fn load_info(
        &self,
        system: &mut impl System,
        title: u64,
        info: &mut Info,
    ) -> Result<(), Error> {
        let Some(file) = self.open_replacement(system, title, "exheader.bin") else {
            return Ok(());
        };
        const SIZES: [usize; 2] = [size_of::<Info>(), size_of::<ExHeader>()];
        file.size()
            .ok()
            .filter(|&size| SIZES.contains(&(size as usize)))
            .and_then(|_| file.read_exact(0, bytes_of_mut(info)))
            .ok_or(Error::Mismatch)?;
        info.aci.local_caps.title_id = title;
        Ok(())
    }

    /// Reads the code that the user has for a title, if any, and returns its size.
    #[doc(alias = "loadTitleCodeSection")]
    pub fn load_code(
        &self,
        system: &mut impl System,
        title: u64,
        image: &mut [u8],
    ) -> Result<Option<usize>, Error> {
        let Some(file) = self.open_replacement(system, title, "code.bin") else {
            return Ok(None);
        };
        let mut read = || {
            let size = usize::try_from(file.size().ok()?).ok()?;
            file.read_exact(0, image.get_mut(..size)?)?;
            Some(size)
        };
        read().map(Some).ok_or(Error::Mismatch)
    }

    fn open_replacement<S: System>(
        &self,
        system: &mut S,
        title: u64,
        name: &str,
    ) -> Option<S::File> {
        if !self.settings.replaces_programs(title) {
            return None;
        }
        let path = TitlePath::in_title_folder(title, name);
        system.open(self.settings.archive, path.as_c_str())
    }

    /// Patches the program in `image`, which has the sections one after the other. After an error
    /// the image can have some of the changes.
    #[doc(alias = "patchCode")]
    pub fn patch(
        &mut self,
        system: &mut impl System,
        program: Program<'_>,
        image: &mut [u8],
    ) -> Result<(), Error> {
        let Program {
            title, sections, ..
        } = program;
        let options = self.settings.options;
        let is_application = is_application(title);
        let is_applet = title >> 32 == 0x0004_0030;
        let is_module = is_system_module(title);
        let mut image = Image::new(image, sections).ok_or(Error::Mismatch)?;

        titles::patch(
            system,
            &self.settings,
            &mut self.has_secure_info_c,
            title,
            sections.flags.remaster_version,
            &mut image,
        )
        .ok_or(Error::Mismatch)?;

        let uses_game_files = options.contains(Options::GAME_PATCHING)
            && !(is_application && self.skips_next_application);
        let uses_code_files = if is_module {
            options.contains(Options::EXTERNAL_FIRMWARE_AND_MODULES)
        } else {
            uses_game_files
        };
        if uses_code_files {
            self.apply_files(system, title, image.bytes, program.size)?;
        }
        if uses_game_files && (is_application || is_applet) {
            if self.settings.has_kernel_extension
                && let Some(locale) = Locale::load(system, self.settings.archive, title)
            {
                system.set_title_locale(title, locale);
            }
            let addresses = Addresses {
                rodata: sections.rodata.address,
                data: sections.data.address,
            };
            layered_fs::patch(system, &self.settings, title, &addresses, &mut image)
                .ok_or(Error::Mismatch)?;
        }
        self.skips_next_application = false;
        Ok(())
    }

    /// Applies the patches of the user for the code. Each one works on the result of the last one.
    fn apply_files(
        &mut self,
        system: &mut impl System,
        title: u64,
        image: &mut [u8],
        mut size: usize,
    ) -> Result<(), Error> {
        let path = TitlePath::code_patch(title, "bps");
        if let Some(new_size) = apply_bps(system, path.as_c_str(), image)? {
            size = new_size;
        }
        let archive = self.settings.archive;
        let path = TitlePath::code_patch(title, "ips");
        if let Some(file) = system.open(archive, path.as_c_str()) {
            size = ips::apply(&file, self.buffer, image, size).ok_or(Error::Mismatch)?;
        }
        let path = TitlePath::code_patch(title, "ups");
        if let Some(file) = system.open(archive, path.as_c_str()) {
            ups::apply(&file, self.buffer, image, size).ok_or(Error::Mismatch)?;
        }
        Ok(())
    }
}

/// Applies a BPS patch, which can only be on the SD card. Returns the new size of the program.
#[doc(alias("patcherApplyCodeBpsPatch", "ApplyCodeBpsPatch"))]
fn apply_bps(
    system: &mut impl System,
    path: &CStr,
    image: &mut [u8],
) -> Result<Option<usize>, Error> {
    let Some(file) = system.open(ArchiveId::SDMC, path) else {
        return Ok(None);
    };
    let patch_size = file.size().unwrap_or(0) as usize;
    system.with_application_memory(|memory| {
        let (source, rest) = memory
            .split_at_mut_checked(image.len())
            .ok_or(Error::Mismatch)?;
        let patch = rest.get_mut(..patch_size).ok_or(Error::Mismatch)?;
        source.copy_from_slice(image);
        file.read_exact(0, patch).ok_or(Error::Mismatch)?;
        bps::apply(source, image, patch).map(Some).ok_or(Error::Bps)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{MockSystem, sections};
    use bytemuck::{Zeroable, bytes_of};
    use std::vec;
    use std::vec::Vec;

    const GAME: u64 = 0x0004_0000_0003_3500;
    const MODULE: u64 = 0x0004_0130_0000_1C02;
    /// Writes "ab" at 0x10.
    const IPS: &[u8] = b"PATCH\0\0\x10\0\x02abEOF";

    fn settings(options: Options) -> Settings {
        Settings {
            options,
            multi_options: MultiOptions(0),
            boot_options: BootOptions(0),
            is_new_3ds: false,
            archive: ArchiveId::SDMC,
            has_kernel_extension: true,
        }
    }

    fn patch(
        system: &mut MockSystem,
        patcher: &mut Patcher<'_>,
        title: u64,
    ) -> Result<Vec<u8>, Error> {
        let sections = sections(0x100, 0x10, 0x10);
        let program = Program {
            title,
            sections: &sections,
            size: 0x100,
        };
        let mut image = vec![0; 0x3000];
        patcher.patch(system, program, &mut image).map(|()| image)
    }

    #[test]
    fn replacements_need_their_options() {
        let mut system = MockSystem::default();
        system.add_file(
            ArchiveId::SDMC,
            c"/luma/titles/0004000000033500/code.bin",
            b"game",
        );
        system.add_file(
            ArchiveId::SDMC,
            c"/luma/sysmodules/0004013000001C02.bin",
            b"no",
        );
        system.add_file(
            ArchiveId::SDMC,
            c"/luma/titles/0004013000001C02/code.bin",
            b"module",
        );
        let mut buffer = Buffer::new();
        let mut load = |options: Options, title: u64, space: usize| {
            let mut image = vec![0; space];
            Patcher::new(settings(options), &mut buffer).load_code(&mut system, title, &mut image)
        };
        let all = Options::GAME_PATCHING | Options::EXTERNAL_FIRMWARE_AND_MODULES;
        assert_eq!(load(Options::GAME_PATCHING, GAME, 4), Ok(Some(4)));
        assert_eq!(load(Options::GAME_PATCHING, GAME, 3), Err(Error::Mismatch));
        assert_eq!(load(Options::GAME_PATCHING, GAME + 0x100, 4), Ok(None));
        assert_eq!(
            load(Options::EXTERNAL_FIRMWARE_AND_MODULES, GAME, 4),
            Ok(None)
        );
        assert_eq!(load(Options::GAME_PATCHING, MODULE, 8), Ok(None));
        assert_eq!(load(all, MODULE, 8), Ok(Some(6)));
    }

    #[test]
    fn header_keeps_the_title() {
        let mut other = Info::zeroed();
        other.aci.local_caps.title_id = 5;
        other.sci.codeset_info.stack_size = 0x4000;
        let bytes = [bytes_of(&other), &[0; 0x400]].concat();
        for (size, works) in [(0x400, true), (0x800, true), (0x7FF, false), (0, false)] {
            let mut system = MockSystem::default();
            let path = c"/luma/titles/0004000000033500/exheader.bin";
            system.add_file(ArchiveId::SDMC, path, &bytes[..size]);
            let mut info = Info::zeroed();
            let mut buffer = Buffer::new();
            let patcher = Patcher::new(settings(Options::GAME_PATCHING), &mut buffer);
            let result = patcher.load_info(&mut system, GAME, &mut info);
            assert_eq!(result.is_ok(), works);
            if works {
                assert_eq!(info.aci.local_caps.title_id, GAME);
                assert_eq!(info.sci.codeset_info.stack_size, 0x4000);
            }
        }
    }

    #[test]
    fn one_application_can_go_without_patches() {
        let mut system = MockSystem::default();
        for path in [
            c"/luma/titles/0004000000033500/code.ips",
            c"/luma/sysmodules/0004013000001C02.ips",
        ] {
            system.add_file(ArchiveId::SDMC, path, IPS);
        }
        let mut buffer = Buffer::new();
        let options = Options::GAME_PATCHING | Options::EXTERNAL_FIRMWARE_AND_MODULES;
        let mut patcher = Patcher::new(settings(options), &mut buffer);
        let mut is_patched = |patcher: &mut Patcher<'_>, title: u64| {
            patch(&mut system, patcher, title).unwrap()[0x10..0x12] == *b"ab"
        };
        assert!(is_patched(&mut patcher, GAME));
        patcher.skips_next_application = true;
        assert!(!is_patched(&mut patcher, GAME));
        assert!(is_patched(&mut patcher, GAME));
        // Any other program that starts takes the place of the application.
        patcher.skips_next_application = true;
        assert!(is_patched(&mut patcher, MODULE));
        assert!(is_patched(&mut patcher, GAME));
    }

    #[test]
    fn damaged_patches_name_their_format() {
        for (path, error) in [
            (c"/luma/titles/0004000000033500/code.bps", Error::Bps),
            (c"/luma/titles/0004000000033500/code.ips", Error::Mismatch),
            (c"/luma/titles/0004000000033500/code.ups", Error::Mismatch),
        ] {
            let mut system = MockSystem::default();
            system.free_memory = 0x4000;
            system.add_file(ArchiveId::SDMC, path, b"not a patch of any kind");
            let mut buffer = Buffer::new();
            let mut patcher = Patcher::new(settings(Options::GAME_PATCHING), &mut buffer);
            assert_eq!(patch(&mut system, &mut patcher, GAME), Err(error));
        }
    }

    #[test]
    fn locale_goes_to_the_kernel() {
        let mut system = MockSystem::default();
        let path = c"/luma/titles/0004000000033500/locale.txt";
        system.add_file(ArchiveId::SDMC, path, b"EUR IT");
        let mut buffer = Buffer::new();
        let mut settings = settings(Options::GAME_PATCHING);
        settings.has_kernel_extension = false;
        patch(&mut system, &mut Patcher::new(settings, &mut buffer), GAME).unwrap();
        assert!(system.locale.is_none());

        settings.has_kernel_extension = true;
        patch(&mut system, &mut Patcher::new(settings, &mut buffer), GAME).unwrap();
        let (title, locale) = system.locale.unwrap();
        assert_eq!((title, locale.packed()), (GAME, 0x423));
    }
}
