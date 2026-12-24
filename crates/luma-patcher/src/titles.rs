// SPDX-License-Identifier: MIT
// Copyright (c) 2016 Yifan Lu
// Copyright (c) 2016-2020 AuroraWright, TuxSH
//! Patches for programs of the system. They look for code that all versions share and return `None`
//! where it is missing.

use ctru_services::fs::ArchiveId;
use luma_config::{MultiOption, Options};

use crate::image::Image;
use crate::version_string::VersionString;
use crate::{Settings, System};

/// `nop`
const NOP: u32 = 0xE320_F000;
/// `mov r0, #0`, `bx lr`
const RETURN_0: [u8; 8] = [0x00, 0x00, 0xA0, 0xE3, 0x1E, 0xFF, 0x2F, 0xE1];
/// `mov r0, #1`, `bx lr`
const RETURN_1: [u8; 8] = [0x01, 0x00, 0xA0, 0xE3, 0x1E, 0xFF, 0x2F, 0xE1];

/// Last year that the date picker of the settings gets to offer.
const LAST_YEAR: u32 = 99;

/// Applies what `title` needs, if anything.
pub(crate) fn patch(
    system: &mut impl System,
    settings: &Settings,
    has_secure_info_c: &mut bool,
    title: u64,
    version: u16,
    image: &mut Image<'_>,
) -> Option<()> {
    match title {
        // Japan, America, Europe
        0x0004_0030_0000_8202 | 0x0004_0030_0000_8F02 | 0x0004_0030_0000_9802 => {
            home_menu(image, version > 4)
        }
        // Korea
        0x0004_0030_0000_A902 => home_menu(image, version > 0),
        // China, Taiwan
        0x0004_0030_0000_A102 | 0x0004_0030_0000_B102 => home_menu(image, true),
        // Japan, America, Europe, China, Korea, Taiwan
        0x0004_0010_0002_0000
        | 0x0004_0010_0002_1000
        | 0x0004_0010_0002_2000
        | 0x0004_0010_0002_6000
        | 0x0004_0010_0002_7000
        | 0x0004_0010_0002_8000 => system_settings(system, settings, image),
        0x0004_0130_0000_8002 => ns(settings, version, image),
        0x0004_0130_0000_3702 if version > 0 => ro(image),
        0x0004_0130_0000_2802 => dlp(image),
        // The same module for each console, and for safe mode.
        _ => match title & !0xF000_0001 {
            0x0004_0130_0000_1702 => cfg(system, has_secure_info_c, image),
            0x0004_0130_0000_1A02 => dsp(image),
            _ => Some(()),
        },
    }
}

fn home_menu(image: &mut Image<'_>, checks_region: bool) -> Option<()> {
    if checks_region {
        image.replace_in_code(&[0x0A, 0x0C, 0x00, 0x10], -31, &RETURN_1)?;
    }

    // Region check of the manuals: `tst`, `beq`, `mov r0, sp`.
    let mut at = 4;
    while at < image.text {
        let is_check = image.word(at + 4) == Some(0xE1A0_000D)
            && image.word(at)? & 0xFFFF_FF00 == 0x0A00_0000
            && image.word(at - 4)? & 0xFFFF_FF00 == 0xE111_0000;
        if is_check {
            image.set_word(at, NOP)?;
            break;
        }
        at += 4;
    }
    // The search only counts as failed if the code ends with a whole word.
    if at == image.text {
        return None;
    }

    // List of DS cartridges that may not start.
    let place = image.find(0..image.text, &[0x10, 0xD1, 0xE5, 0x08, 0x00, 0x8D])?;
    let function = image.function_start(place.checked_sub(1)?)?;
    image.write(function, &RETURN_0)
}

fn system_settings(
    system: &mut impl System,
    settings: &Settings,
    image: &mut Image<'_>,
) -> Option<()> {
    if settings.options.contains(Options::PATCH_VERSION_STRING) {
        let emunand = settings.emunand();
        let text = VersionString::load(system, settings.archive, emunand.is_some())
            .unwrap_or_else(|| VersionString::standard(emunand));
        image.replace_in_code(b"V\0e\0", 0, text.as_bytes())?;
    }

    // The date picker ends at the year 2050. The first check runs when it opens.
    let limit = |image: &mut Image<'_>, at: usize| {
        let instruction = image.word(at)? & !0xFF | LAST_YEAR;
        image.set_word(at, instruction)
    };
    let find = |image: &Image<'_>, matches: fn(&Image<'_>, usize) -> Option<bool>| {
        (0..image.text)
            .step_by(4)
            .find(|&at| matches(image, at) == Some(true))
    };
    // `cmp rX, #50`, any instruction, `movgt rY, #50`
    let load = find(image, |image, at| {
        Some(
            image.word(at)? & 0xFFF0_FFFF == 0xE350_0032
                && image.word(at + 8)? & 0xFFFF_0FFF == 0xC3A0_0032,
        )
    })?;
    limit(image, load)?;
    limit(image, load + 8)?;

    // `add r0, r0, #1`, `cmp r0, #50`. The way back from the first to the last year follows.
    let step = find(image, |image, at| {
        Some(image.word(at)? == 0xE280_0001 && image.word(at + 4)? == 0xE350_0032)
    })?;
    limit(image, step + 4)?;
    limit(image, step + 36)
}

fn ns(settings: &Settings, version: u16, image: &mut Image<'_>) -> Option<()> {
    // Updates from cartridges of other regions, which would stop these from starting.
    if version > 4 {
        let (pattern, patch) = ([0x0C, 0x18, 0xE1, 0xD8], [0x0B, 0x18, 0x21, 0xC8]);
        let count = image.replace(0..image.text, &pattern, 0, &patch, 2);
        if count == 0 || count == 1 && version > 0xB {
            return None;
        }
    }

    let cpu = settings.multi_options.get(MultiOption::NewCpu);
    if settings.is_new_3ds && cpu != 0 {
        // Moves the code that picks clock and L2 cache up to make room for one more instruction.
        let at = image.find(0..image.text, &[0x0C, 0x00, 0x94, 0x15])?;
        let base = at.checked_sub(16)?;
        let word = |index: usize| image.word(base + 4 * index);
        let words = [
            word(1)?,
            word(3)?,
            word(2)?,
            word(4)?,
            word(5)?,
            word(6)?,
            word(7)?,
            // `orr r0, r0, #cpu`
            0xE380_0000 | cpu,
        ];
        for (index, word) in words.into_iter().enumerate() {
            image.set_word(base + 4 * index, word)?;
        }
    }

    // List of titles that need an update.
    if version > 0x12 {
        const LIST_END: u32 = 0xCC01_0000;
        let start = image.find(image.rodata.clone(), &[0x00, 0xB1, 0x15, 0x00])? + 1;
        let mut end = start + 8;
        while image.word(end)? != LIST_END {
            if end + 12 >= image.rodata.end {
                return None;
            }
            end += 8;
        }
        image.bytes.get_mut(start..end)?.fill(0);
    }
    Some(())
}

fn cfg(
    system: &mut impl System,
    has_secure_info_c: &mut bool,
    image: &mut Image<'_>,
) -> Option<()> {
    // Signature of `SecureInfo`, which has the region of the console.
    image.replace_in_code(&[0x06, 0x46, 0x10, 0x48], 0, &[0x00, 0x26])?;

    *has_secure_info_c = *has_secure_info_c
        || system
            .open(ArchiveId::NAND_RW, c"/sys/SecureInfo_C")
            .is_some();
    if *has_secure_info_c {
        // The last letter of the paths of `SecureInfo_A` and `SecureInfo_B`.
        let rodata = image.rodata.clone();
        if image.replace(rodata, b"S\0e\0c\0", 22, b"C\0", 2) != 2 {
            return None;
        }
    }
    Some(())
}

/// Signature of CRR files, then hashes of CRO and CRR files.
fn ro(image: &mut Image<'_>) -> Option<()> {
    image.replace_in_code(&[0x20, 0xA0, 0xE1, 0x8B], -9, &RETURN_0)?;
    image.replace_in_code(&[0xE1, 0x30, 0x40, 0x2D], 1, &RETURN_0)?;
    image.replace_in_code(&[0x2D, 0xE9, 0x01, 0x70], -2, &RETURN_0)
}

/// Region checks of the host and of the client.
fn dlp(image: &mut Image<'_>) -> Option<()> {
    const CLIENT: [u8; 12] = [
        0x20, 0x82, 0xA8, 0x7E, 0x00, 0x28, 0x00, 0xD0, 0x01, 0x20, 0xA0, 0x77,
    ];
    /// `mov r8, r8` in Thumb code
    const THUMB_NOP: [u8; 2] = [0xC0, 0x46];

    image.replace_in_code(&[0x0C, 0xAC, 0xC0, 0xD8], 0, &[0; 4])?;
    let start = image.find(0..image.text, &CLIENT)?;
    let end = image.bytes.len().min(start + image.text);
    (image.replace(start..end, &[0x42], 1, &THUMB_NOP, 1) == 1).then_some(())
}

/// Signature of the firmware for the DSP.
fn dsp(image: &mut Image<'_>) -> Option<()> {
    // `mov r2, #0`
    image.replace_in_code(
        &[0xE3, 0x10, 0x10, 0x80, 0xE2],
        -3,
        &[0x00, 0x20, 0xA0, 0xE3],
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{MockSystem, sections};
    use luma_config::{BootOptions, MultiOptions};
    use std::vec;
    use std::vec::Vec;

    const TEXT: usize = 0x800;
    const RODATA: usize = 0x1000;

    /// An image with these bytes in it.
    fn image(parts: &[(usize, &[u8])]) -> Vec<u8> {
        let mut bytes = vec![0; 0x3000];
        for &(at, part) in parts {
            bytes[at..][..part.len()].copy_from_slice(part);
        }
        bytes
    }

    fn settings() -> Settings {
        let mut multi_options = MultiOptions(0);
        multi_options.set(MultiOption::NewCpu, 3);
        Settings {
            options: Options::PATCH_VERSION_STRING,
            multi_options,
            boot_options: BootOptions::new(true, 1, false, false),
            is_new_3ds: true,
            archive: ArchiveId::SDMC,
            has_kernel_extension: true,
        }
    }

    /// Patches the image with `parts`, and expects `changes` in it.
    fn check(
        system: &mut MockSystem,
        (title, version): (u64, u16),
        parts: &[(usize, &[u8])],
        changes: &[(usize, &[u8])],
    ) {
        let mut patched = image(parts);
        let mut run = |bytes: &mut Vec<u8>| {
            let sections = sections(TEXT as u32, 0x800, 0x100);
            let mut image = Image::new(bytes, &sections).unwrap();
            patch(system, &settings(), &mut false, title, version, &mut image)
        };
        assert_eq!(run(&mut patched), Some(()));
        assert!(patched == image(&[parts, changes].concat()));
        // Every one of the parts has to be there.
        for missing in 0..parts.len() {
            let mut rest = parts.to_vec();
            rest.remove(missing);
            assert_eq!(run(&mut image(&rest)), None, "{missing}");
        }
    }

    #[test]
    fn home_menu_in_all_regions() {
        let parts: [(usize, &[u8]); 3] = [
            (0x100, &[0x0A, 0x0C, 0x00, 0x10]),
            (0x302, &[0x2D, 0xE9]),
            (0x321, &[0x10, 0xD1, 0xE5, 0x08, 0x00, 0x8D]),
        ];
        let check = [
            0x01, 0x00, 0x11, 0xE1, 0x05, 0x00, 0x00, 0x0A, 0x0D, 0x00, 0xA0, 0xE1,
        ];
        let expected = [
            (0x100 - 31, &RETURN_1[..]),
            (0x204, &[0x00, 0xF0, 0x20, 0xE3]),
            (0x300, &RETURN_0),
        ];
        for (title, version) in [
            (0x0004_0030_0000_8202, 5),
            (0x0004_0030_0000_A902, 1),
            (0x0004_0030_0000_B102, 0),
        ] {
            let mut bytes = image(&[&parts[..], &[(0x200, &check)]].concat());
            let mut wanted = bytes.clone();
            for (at, part) in expected {
                wanted[at..][..part.len()].copy_from_slice(part);
            }
            let sections = sections(TEXT as u32, 0, 0);
            let mut image = Image::new(&mut bytes, &sections).unwrap();
            let system = &mut MockSystem::default();
            let result = patch(system, &settings(), &mut false, title, version, &mut image);
            assert_eq!(result, Some(()));
            assert!(bytes == wanted);
        }
    }

    #[test]
    fn version_and_years_of_the_settings() {
        let years = [
            0x32, 0x00, 0x54, 0xE3, 0x00, 0xF0, 0x20, 0xE3, 0x32, 0x40, 0xA0, 0xC3,
        ];
        let step = [0x01, 0x00, 0x80, 0xE2, 0x32, 0x00, 0x50, 0xE3];
        check(
            &mut MockSystem::default(),
            (0x0004_0010_0002_2000, 0),
            &[(0x101, b"V\0e\0r\0.\0"), (0x200, &years), (0x400, &step)],
            &[
                (0x101, b"E\0m\0u\x002\0"),
                (0x200, &[99]),
                (0x208, &[99]),
                (0x404, &[99]),
                (0x424, &[99]),
            ],
        );
    }

    #[test]
    fn title_updates_in_ns() {
        let list_end = [0x00, 0x00, 0x01, 0xCC];
        check(
            &mut MockSystem::default(),
            (0x0004_0130_0000_8002, 0x13),
            &[
                (0x101, &[0x0C, 0x18, 0xE1, 0xD8]),
                (0x181, &[0x0C, 0x18, 0xE1, 0xD8]),
                (0x210, &[0x0C, 0x00, 0x94, 0x15]),
                (RODATA + 0x40, &[0x00, 0xB1, 0x15, 0x00, 7, 7, 7, 7]),
                (RODATA + 0x51, &list_end),
            ],
            &[
                (0x101, &[0x0B, 0x18, 0x21, 0xC8]),
                (0x181, &[0x0B, 0x18, 0x21, 0xC8]),
                (0x20C, &[0x0C, 0x00, 0x94, 0x15]),
                (0x210, &[0; 12]),
                (0x21C, &[3, 0, 0x80, 0xE3]),
                (RODATA + 0x41, &[0; 16]),
            ],
        );
    }

    #[test]
    fn region_of_cfg() {
        let mut system = MockSystem::default();
        let code: (usize, &[u8]) = (0x123, &[0x06, 0x46, 0x10, 0x48]);
        let path = b"S\0e\0c\0u\0r\0e\0I\0n\0f\0o\0_\0A\0";
        // The first is for safe mode, and the second for the New 3DS.
        for title in [0x0004_0130_0000_1703, 0x0004_0130_2000_1702] {
            check(&mut system, (title, 0), &[code], &[(0x123, &[0, 0x26])]);
        }
        system.add_file(ArchiveId::NAND_RW, c"/sys/SecureInfo_C", b"");
        check(
            &mut system,
            (0x0004_0130_0000_1702, 0),
            &[code, (RODATA + 1, path), (RODATA + 0x41, path)],
            &[
                (0x123, &[0, 0x26]),
                (RODATA + 23, b"C"),
                (RODATA + 0x41 + 22, b"C"),
            ],
        );
    }

    #[test]
    fn signatures_and_regions() {
        let system = &mut MockSystem::default();
        check(
            system,
            (0x0004_0130_0000_3702, 1),
            &[
                (0x109, &[0x20, 0xA0, 0xE1, 0x8B]),
                (0x1FF, &[0xE1, 0x30, 0x40, 0x2D, 0xE9]),
                (0x302, &[0x2D, 0xE9, 0x01, 0x70]),
            ],
            &[(0x100, &RETURN_0), (0x200, &RETURN_0), (0x300, &RETURN_0)],
        );
        let client = [
            0x20, 0x82, 0xA8, 0x7E, 0x00, 0x28, 0x00, 0xD0, 0x01, 0x20, 0xA0, 0x77, 0x01, 0x42,
        ];
        check(
            system,
            (0x0004_0130_0000_2802, 0),
            &[(0x111, &[0x0C, 0xAC, 0xC0, 0xD8]), (0x202, &client)],
            &[(0x111, &[0; 4]), (0x210, &[0xC0, 0x46])],
        );
        check(
            system,
            (0x0004_0130_2000_1A02, 0),
            &[(0x103, &[0xE3, 0x10, 0x10, 0x80, 0xE2])],
            &[(0x100, &[0x00, 0x20, 0xA0, 0xE3])],
        );
    }

    #[test]
    fn other_titles_stay_the_same() {
        // The first version of `ro` has other code.
        for title in [0x0004_0130_0000_3702, 0x0004_0000_0003_3500] {
            check(&mut MockSystem::default(), (title, 0), &[], &[]);
        }
    }
}
