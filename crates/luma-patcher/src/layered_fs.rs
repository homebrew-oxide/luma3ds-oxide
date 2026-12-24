// SPDX-License-Identifier: MIT
// Copyright (c) 2016 Yifan Lu
// Copyright (c) 2016-2020 AuroraWright, TuxSH, delebile
//! Has a program look for the files of its RomFS in a folder of the user first.

use crate::image::{Image, find};
use crate::path::TitlePath;
use crate::{PAGE_SIZE, Settings, System};

/// Address of the code of every program.
const PROGRAM_BASE: u32 = 0x10_0000;

/// `nop`
const NOP: u32 = 0xE320_F000;
/// `svc #0x2D`, which is `ConnectToPort`
const CONNECT_TO_PORT: u32 = 0xEF00_002D;

/// Where the parts of [`PAYLOAD`] are that depend on the program, as indices of words.
mod slot {
    /// First instruction of `open_file_directly`, then a branch to its second one.
    pub const OPEN_FILE_DIRECTLY: usize = 1;
    /// The same for `try_open_file`.
    pub const TRY_OPEN_FILE: usize = 4;
    pub const UNMOUNT_ARCHIVE: usize = 10;
    pub const MOUNT_ARCHIVE: usize = 14;
    pub const REGISTER_ARCHIVE: usize = 19;
    pub const ARCHIVE_ID: usize = 65;
    pub const UPDATE_MOUNT: usize = 67;
    pub const PATH_ADDRESS: usize = 68;
}

/// The code that goes into the program. The words that are zero here get their value later.
///
/// `open_file_directly` starts with it. When that opens the RomFS, it mounts the archive with the
/// folder of the user as `lf:`. `try_open_file` starts with the fourth word. It replaces the name
/// of the mount in a path into the RomFS with `lf:` and the folder, and tries that file first.
#[rustfmt::skip]
#[doc(alias = "romfsRedirPatch")]
const PAYLOAD: [u32; 69] = [
    0xEA00_0004, //         b      mount_archive
    // open_file_directly:
    0,           //         first instruction of the function
    0,           //         b      to the second one
    0xEA00_0012, //         b      redirect
    // try_open_file:
    0,           //         first instruction of the function
    0,           //         b      to the second one
    // mount_archive:
    0xE353_0003, //         cmp    r3, #3
    0x1AFF_FFF8, //         bne    open_file_directly
    0xE92D_401F, //         push   {r0-r4, lr}
    0xE28F_00D4, //         adr    r0, name
    0,           //         bl     unmount_archive
    0xE24D_D004, //         sub    sp, sp, #4
    0xE59F_10CC, //         ldr    r1, archive_id
    0xE1A0_000D, //         mov    r0, sp
    0,           //         bl     mount_archive of the program
    0xE3A0_3000, //         mov    r3, #0
    0xE3A0_2000, //         mov    r2, #0
    0xE59D_1000, //         ldr    r1, [sp]
    0xE28F_00B0, //         adr    r0, name
    0,           //         bl     register_archive
    0xE28D_D004, //         add    sp, sp, #4
    0xE8BD_401F, //         pop    {r0-r4, lr}
    0xEAFF_FFE9, //         b      open_file_directly
    // redirect:
    0xE92D_5FFF, //         push   {r0-r12, lr}
    0xE28F_30A0, //         adr    r3, rom_mount
    0xEB00_001C, //         bl     compare
    0x128F_309C, //         adrne  r3, update_mount
    0x1B00_001A, //         blne   compare
    0x1A00_0015, //         bne    leave
    0xE24D_DB01, //         sub    sp, sp, #0x400
    0xE92D_000F, //         push   {r0-r3}
    0xE28D_0010, //         add    r0, sp, #16
    0xE59F_3088, //         ldr    r3, path_address
    // copy_folder:
    0xE4D3_2001, //         ldrb   r2, [r3], #1
    0xE352_0000, //         cmp    r2, #0
    0x10C0_20B2, //         strhne r2, [r0], #2
    0x1AFF_FFFB, //         bne    copy_folder
    // skip_mount:
    0xE0D1_20B2, //         ldrh   r2, [r1], #2
    0xE352_003A, //         cmp    r2, #':'
    0x1AFF_FFFC, //         bne    skip_mount
    // Some games have two slashes after the mount. This leaves one of them out.
    0xE1D1_30B2, //         ldrh   r3, [r1, #2]
    0xE353_002F, //         cmp    r3, #'/'
    // copy_file:
    0xE0D1_20B2, //         ldrh   r2, [r1], #2
    0x10C0_20B2, //         strhne r2, [r0], #2
    0xE352_0000, //         cmp    r2, #0
    0x1AFF_FFFB, //         bne    copy_file
    0xE8BD_000F, //         pop    {r0-r3}
    0xE1A0_100D, //         mov    r1, sp
    0xEBFF_FFD2, //         bl     try_open_file
    0xE28D_DB01, //         add    sp, sp, #0x400
    0xE350_0000, //         cmp    r0, #0
    // leave:
    0xE8BD_5FFF, //         pop    {r0-r12, lr}
    0x03A0_0000, //         moveq  r0, #0
    0x012F_FF1E, //         bxeq   lr
    0xEAFF_FFCC, //         b      try_open_file
    // compare:
    0xE1A0_9001, //         mov    r9, r1
    0xE283_A004, //         add    r10, r3, #4
    // compare_character:
    0xE4D3_C001, //         ldrb   r12, [r3], #1
    0xE4D9_B002, //         ldrb   r11, [r9], #2
    0xE15B_000C, //         cmp    r11, r12
    0x112F_FF1E, //         bxne   lr
    0xE15A_0003, //         cmp    r10, r3
    0x1AFF_FFF9, //         bne    compare_character
    0xE12F_FF1E, //         bx     lr
    u32::from_le_bytes(*b"lf:\0"), // name
    0,                             // archive_id
    u32::from_le_bytes(*b"rom:"),  // rom_mount
    0,                             // update_mount
    0,                             // path_address
];
const PAYLOAD_SIZE: usize = size_of_val(&PAYLOAD);
const TRY_OPEN_FILE_ENTRY: usize = 12;

/// `lf:`, the folder and a zero.
const PATH_SIZE: usize = 39;

/// Functions of the file system library in the program.
#[derive(Debug, PartialEq, Eq)]
struct Symbols {
    mount_archive: usize,
    register_archive: usize,
    try_open_file: usize,
    open_file_directly: usize,
    /// Old programs do not have it.
    unmount_archive: Option<usize>,
}

impl Symbols {
    /// Looks for instructions that only these functions have.
    #[doc(alias = "findLayeredFsSymbols")]
    fn find(image: &Image<'_>) -> Option<Self> {
        let mut mount = None;
        let mut register = None;
        let mut try_open = None;
        let mut open_directly = None;
        let mut unmount = None;

        let code = image.text().as_chunks().0;
        for (index, &word) in code.iter().enumerate() {
            let has = |offset: usize, mask: u32, value: u32| {
                let word = code.get(index + offset);
                word.is_some_and(|&word| u32::from_le_bytes(word) & mask == value)
            };
            let symbol = match u32::from_le_bytes(word) {
                0xE597_0010 if has(1, !0, 0xE1CD_20D8) && has(2, 0xFF_FFFF, 0x8D_0000) => {
                    &mut mount
                }
                0xE24D_D028
                    if has(1, !0, 0xE1A0_4000)
                        && has(2, !0, 0xE59F_60A8)
                        && has(3, !0, 0xE3A0_C001) =>
                {
                    &mut mount
                }
                0xE284_4001 if has(1, !0, 0xE354_0020) && has(2, !0, 0x3AFF_FFF0) => &mut unmount,
                0xE353_003A
                    if has(1, 0xFFFF_FF0F, 0x0A00_0009) && has(2, 0xFFFF_0FF0, 0xE1A0_0400) =>
                {
                    &mut unmount
                }
                0xE350_0008
                    if has(1, 0xFFF0_0FF0, 0xE180_0400) && has(2, 0xFFF0_0FF0, 0xE180_0FC0) =>
                {
                    &mut register
                }
                0xE351_003A
                    if has(1, !0, 0x1AFF_FFFC)
                        && has(13, !0, 0xE590_C000)
                        && has(15, !0, 0xE12F_FF3C) =>
                {
                    &mut try_open
                }
                0x0803_0204 => &mut open_directly,
                _ => continue,
            };
            if symbol.is_none() {
                *symbol = image.function_start(4 * index);
            }
        }
        Some(Self {
            mount_archive: mount?,
            register_archive: register?,
            try_open_file: try_open?,
            open_file_directly: open_directly?,
            unmount_archive: unmount,
        })
    }
}

/// Free space in the padding behind a section of `len` bytes.
fn padding(len: usize) -> usize {
    len.next_multiple_of(PAGE_SIZE as usize) - len
}

/// The offset between the instruction at `from` and the one at `to`, as a branch has it.
fn branch_offset(from: usize, to: usize) -> u32 {
    let distance = (to as i32).wrapping_sub(from as i32) >> 2;
    distance.wrapping_sub(2) as u32 & 0xFF_FFFF
}

/// `b`
fn branch(from: usize, to: usize) -> u32 {
    0xEA00_0000 | branch_offset(from, to)
}

/// `bl`
fn branch_link(from: usize, to: usize) -> u32 {
    0xEB00_0000 | branch_offset(from, to)
}

/// Finds a place for the payload: the padding after the code, or `throwFatalError`.
fn payload_place(image: &Image<'_>) -> Option<usize> {
    if padding(image.text) >= PAYLOAD_SIZE {
        return Some(image.text);
    }
    let code = image.text().as_chunks().0;
    let word = |index: usize| code.get(index).map(|&word| u32::from_le_bytes(word));

    let connect = (1..code.len()).find(|&index| word(index) == Some(CONNECT_TO_PORT))? - 1;
    // Of the functions that connect to a port, `srvInit` waits until the port is there. For that
    // it checks for a certain error, and the one to replace does not.
    let does_not_wait = |&start: &usize| {
        (start / 4 + 1..)
            .map_while(word)
            .take_while(|word| word >> 16 != 0xE92D)
            .all(|word| word != 0xE200_167E)
    };
    (1..code.len())
        .filter(|&index| word(index) == Some(branch_link(4 * index, 4 * connect)))
        .filter_map(|index| image.function_start(4 * index))
        .find(does_not_wait)
}

/// Finds a place for the path: the padding after the read-only data or the data, or a function
/// that programs do not need. Returns its offset and its address.
fn path_place(image: &Image<'_>, addresses: &Addresses) -> Option<(usize, u32)> {
    for (section, address) in [
        (&image.rodata, addresses.rodata),
        (&image.data, addresses.data),
    ] {
        if padding(section.len()) >= PATH_SIZE {
            return Some((section.end, address + section.len() as u32));
        }
    }
    let code = image.text().as_chunks().0;
    let start = code
        .iter()
        .enumerate()
        .filter(|(_, word)| u32::from_le_bytes(**word) == 0xE3A0_0B42)
        .find_map(|(index, _)| image.function_start(4 * index))?;
    Some((start, PROGRAM_BASE + start as u32))
}

/// Name under which the program mounts the RomFS of its update.
fn update_mount(image: &Image<'_>, title: u64) -> [u8; 4] {
    const NAMES: [(&[u8], [u8; 4]); 5] = [
        (b"\0ro2:", *b"ro2:"),
        (b"\0rom2:", *b"rom2"),
        (b"\0rex:", *b"rex:"),
        (b"\0patch:", *b"patc"),
        (b"\0ext:", *b"ext:"),
    ];
    // Mario Kart 7 has a name that would match in other programs too. The Chinese one never got
    // an update.
    if let 0x0003_0600 | 0x0003_0700 | 0x0003_0800 | 0x0003_0A00 | 0x0008_B400 = title as u32 {
        return *b"pat1";
    }
    NAMES
        .iter()
        .find(|(pattern, _)| find(image.bytes, pattern).is_some())
        .map_or(*b"rom:", |&(_, name)| name)
}

/// Where the program has its sections in memory.
pub(crate) struct Addresses {
    pub rodata: u32,
    pub data: u32,
}

/// Patches the program if there is a folder `romfs` for it.
#[doc(alias = "patchLayeredFs")]
pub(crate) fn patch(
    system: &mut impl System,
    settings: &Settings,
    title: u64,
    addresses: &Addresses,
    image: &mut Image<'_>,
) -> Option<()> {
    let folder = TitlePath::in_title_folder(title, "romfs");
    if !system.has_folder(settings.archive, folder.as_c_str()) {
        return Some(());
    }
    insert_payload(settings, title, addresses, image, &folder)
}

// The stack of the loader has 4 KiB, so the payload must not be on it during a request to `fs`.
#[inline(never)]
fn insert_payload(
    settings: &Settings,
    title: u64,
    addresses: &Addresses,
    image: &mut Image<'_>,
    folder: &TitlePath,
) -> Option<()> {
    let symbols = Symbols::find(image)?;
    // Nothing can be at the start of the program. That is its entry point.
    let start = payload_place(image).filter(|&start| start != 0)?;
    let (path, path_address) = path_place(image, addresses).filter(|&(path, _)| path != 0)?;
    let update_mount = update_mount(image, title);

    let mut payload = PAYLOAD;
    let place = |slot: usize| start + 4 * slot;
    for (slot, function) in [
        (slot::OPEN_FILE_DIRECTLY, symbols.open_file_directly),
        (slot::TRY_OPEN_FILE, symbols.try_open_file),
    ] {
        payload[slot] = image.word(function)?;
        payload[slot + 1] = branch(place(slot + 1), function + 4);
    }
    for (slot, function) in [
        (slot::MOUNT_ARCHIVE, Some(symbols.mount_archive)),
        (slot::REGISTER_ARCHIVE, Some(symbols.register_archive)),
        (slot::UNMOUNT_ARCHIVE, symbols.unmount_archive),
    ] {
        payload[slot] = function.map_or(NOP, |function| branch_link(place(slot), function));
    }
    payload[slot::ARCHIVE_ID] = settings.archive.0;
    payload[slot::UPDATE_MOUNT] = u32::from_le_bytes(update_mount);
    payload[slot::PATH_ADDRESS] = path_address;

    for (index, word) in payload.into_iter().enumerate() {
        image.set_word(place(index), word)?;
    }
    image.write(path, b"lf:")?;
    image.write(path + 3, folder.as_c_str().to_bytes_with_nul())?;
    for (function, entry) in [
        (symbols.open_file_directly, start),
        (symbols.try_open_file, start + TRY_OPEN_FILE_ENTRY),
    ] {
        image.set_word(function, branch(function, entry))?;
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{MockSystem, sections};
    use ctru_services::fs::ArchiveId;
    use luma_config::{BootOptions, MultiOptions, Options};
    use std::vec;
    use std::vec::Vec;

    const TITLE: u64 = 0x0004_0000_0003_3500;
    const PUSH: u32 = 0xE92D_4010;

    const MOUNT: usize = 0x100;
    const REGISTER: usize = 0x200;
    const TRY_OPEN: usize = 0x300;
    const OPEN_DIRECTLY: usize = 0x400;
    const UNMOUNT: usize = 0x500;

    /// Code with all functions. `size` is the one of the code, which fills up to two pages.
    fn program(size: usize) -> Vec<u8> {
        let mut image = vec![0; 0x5000];
        let functions: [(usize, &[(usize, u32)]); 5] = [
            (
                MOUNT,
                &[(4, 0xE597_0010), (5, 0xE1CD_20D8), (6, 0xE58D_0000)],
            ),
            (
                REGISTER,
                &[(3, 0xE350_0008), (4, 0xE183_1405), (5, 0xE180_0FC2)],
            ),
            (
                TRY_OPEN,
                &[
                    (1, 0xE351_003A),
                    (2, 0x1AFF_FFFC),
                    (14, 0xE590_C000),
                    (16, 0xE12F_FF3C),
                ],
            ),
            (OPEN_DIRECTLY, &[(9, 0x0803_0204)]),
            (
                UNMOUNT,
                &[(2, 0xE284_4001), (3, 0xE354_0020), (4, 0x3AFF_FFF0)],
            ),
        ];
        for (start, words) in functions {
            set(&mut image, start, PUSH);
            for &(index, word) in words {
                set(&mut image, start + 4 * index, word);
            }
        }
        assert!(size > UNMOUNT + 0x20);
        image
    }

    fn set(image: &mut [u8], at: usize, word: u32) {
        image[at..at + 4].copy_from_slice(&word.to_le_bytes());
    }

    fn get(image: &[u8], at: usize) -> u32 {
        crate::image::word(image, at).unwrap()
    }

    fn run(image: &mut [u8], [text, rodata, data]: [u32; 3], has_folder: bool) -> Option<()> {
        let mut system = MockSystem::default();
        if has_folder {
            let path = c"/luma/titles/0004000000033500/romfs";
            system.add_folder(ArchiveId::SDMC, path);
        }
        let settings = Settings {
            options: Options::GAME_PATCHING,
            multi_options: MultiOptions(0),
            boot_options: BootOptions(0),
            is_new_3ds: false,
            archive: ArchiveId::SDMC,
            has_kernel_extension: true,
        };
        let info = sections(text, rodata, data);
        let addresses = Addresses {
            rodata: info.rodata.address,
            data: info.data.address,
        };
        let mut image = Image::new(image, &info).unwrap();
        patch(&mut system, &settings, TITLE, &addresses, &mut image)
    }

    /// Follows the branch at `at`.
    fn target(image: &[u8], at: usize) -> usize {
        let word = get(image, at);
        assert!(matches!(word >> 24, 0xEA | 0xEB));
        let offset = ((word << 8) as i32 >> 6) + 8;
        at.checked_add_signed(offset as isize).unwrap()
    }

    #[test]
    fn payload_behind_the_code() {
        const START: usize = 0x1800;
        let mut image = program(START);
        image[0x2020..0x2026].copy_from_slice(b"\0rom2:");
        run(&mut image, [START as u32, 0x100, 0x100], true).unwrap();

        assert_eq!(target(&image, OPEN_DIRECTLY), START);
        assert_eq!(target(&image, TRY_OPEN), START + TRY_OPEN_FILE_ENTRY);
        for (slot, place) in [
            (slot::OPEN_FILE_DIRECTLY + 1, OPEN_DIRECTLY + 4),
            (slot::TRY_OPEN_FILE + 1, TRY_OPEN + 4),
            (slot::MOUNT_ARCHIVE, MOUNT),
            (slot::REGISTER_ARCHIVE, REGISTER),
            (slot::UNMOUNT_ARCHIVE, UNMOUNT),
        ] {
            assert_eq!(target(&image, START + 4 * slot), place);
        }
        let payload = |slot: usize| get(&image, START + 4 * slot);
        assert_eq!(payload(0), PAYLOAD[0]);
        assert_eq!(payload(slot::OPEN_FILE_DIRECTLY), PUSH);
        assert_eq!(payload(slot::TRY_OPEN_FILE), PUSH);
        assert_eq!(payload(slot::ARCHIVE_ID), ArchiveId::SDMC.0);
        assert_eq!(payload(slot::UPDATE_MOUNT), u32::from_le_bytes(*b"rom2"));
        assert_eq!(payload(slot::PATH_ADDRESS), 0x10_2100);
        let path = b"lf:/luma/titles/0004000000033500/romfs\0";
        assert_eq!(image[0x2100..][..PATH_SIZE], *path);
    }

    #[test]
    fn payload_in_place_of_functions() {
        const ERROR: usize = 0x700;
        const CONNECT: usize = 0x600;
        let sizes = [0x2000, 0x1000, 0x1000];
        let mut image = program(0x2000);
        // `srvInit` comes first and has to stay.
        set(&mut image, CONNECT + 4, CONNECT_TO_PORT);
        for (start, waits) in [(0x680, true), (ERROR, false)] {
            set(&mut image, start, PUSH);
            set(&mut image, start + 8, branch_link(start + 8, CONNECT));
            if waits {
                set(&mut image, start + 16, 0xE200_167E);
            }
        }
        let mut without_path = image.clone();
        assert_eq!(run(&mut without_path, sizes, true), None);

        set(&mut image, 0x1000, PUSH);
        set(&mut image, 0x1010, 0xE3A0_0B42);
        run(&mut image, sizes, true).unwrap();
        assert_eq!(target(&image, OPEN_DIRECTLY), ERROR);
        let address = get(&image, ERROR + 4 * slot::PATH_ADDRESS);
        assert_eq!(address, PROGRAM_BASE + 0x1000);
        assert_eq!(&image[0x1000..0x1004], b"lf:/");
    }

    #[test]
    fn programs_without_the_functions() {
        let sizes = [0x1800, 0x100, 0x100];
        for (function, needed) in [
            (MOUNT, true),
            (REGISTER, true),
            (TRY_OPEN, true),
            (OPEN_DIRECTLY, true),
            (UNMOUNT, false),
        ] {
            let mut image = program(0x1800);
            image[function..function + 0x60].fill(0);
            let result = run(&mut image, sizes, true);
            assert_eq!(result.is_none(), needed);
            if !needed {
                assert_eq!(get(&image, 0x1800 + 4 * slot::UNMOUNT_ARCHIVE), NOP);
            }
        }

        let mut image = program(0x1800);
        assert_eq!(run(&mut image, sizes, false), Some(()));
        assert!(image == program(0x1800));
    }
}
