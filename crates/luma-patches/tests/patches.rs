// SPDX-License-Identifier: GPL-3.0-or-later
//! The expected values agree with those of the original on the same input.

use luma_patches::*;

type Patch = fn(&mut [u8]) -> Result;

/// Runs a patch on `input` between other bytes, and once on bytes without the pattern.
fn check(patch: Patch, input: &[u8], output: &[u8]) {
    assert_eq!(input.len(), output.len());
    let surround = |bytes: &[u8]| [&[0x11; 7], bytes, &[0x11; 5]].concat();
    let mut code = surround(input);
    assert_eq!(patch(&mut code), Ok(()));
    assert_eq!(code, surround(output));

    let mut other = vec![0x11; 0x40];
    assert_eq!(patch(&mut other), Err(PatchError));
    assert_eq!(other, [0x11; 0x40]);
}

#[test]
fn process9() {
    check(
        patch_signature_checks,
        &[0xC0, 0x1C, 0x76, 0xE7, 0x70, 0xB5, 0x22, 0x4D, 0x0C],
        &[0x00, 0x20, 0x76, 0xE7, 0x00, 0x20, 0x70, 0x47, 0x0C],
    );
    check(
        patch_old_signature_checks,
        &[0xC0, 0x1C, 0xBD, 0xE7, 0x70, 0xB5, 0x23, 0x4E, 0x0C],
        &[0x00, 0x20, 0xBD, 0xE7, 0x00, 0x20, 0x70, 0x47, 0x0C],
    );
    check(
        patch_firm_writes,
        b"\x00\x28\x01\xDAexe:",
        b"\x00\x20\xC0\x46exe:",
    );
    check(
        patch_old_firm_writes,
        &[0x04, 0x1E, 0x1D, 0xDB],
        &[0x00, 0x24, 0x1D, 0xE0],
    );
    check(
        patch_zero_key_ncch_check,
        &[0x07, 0x28, 0x2A, 0xD0, 0x08],
        &[0x01, 0x20, 0x2A, 0xD0, 0x08],
    );
    check(
        patch_nand_ncch_check,
        &[0x09, 0x09, 0x07, 0xD1, 0x28, 0x7A],
        &[0x01, 0x20, 0x07, 0xD1, 0x28, 0x7A],
    );
    check(
        patch_developer_common_key_check,
        &[0x03, 0x7C, 0x28, 0x00],
        &[0x01, 0x23, 0x28, 0x00],
    );
    check(
        patch_access_checks,
        &[0x09, 0x09, 0x09, 0x00, 0x08, 0x49, 0x68],
        &[0x01, 0x20, 0x70, 0x47, 0x08, 0x49, 0x68],
    );
}

#[test]
fn legacy_process9() {
    check(
        patch_legacy_signature_checks,
        &[0x47, 0xC1, 0x17, 0x49, 0x09, 0x09, 0x09],
        &[0x47, 0x00, 0x20, 0x4E, 0xB0, 0x70, 0xBD],
    );
    check(
        patch_twl_signature_checks,
        &[0x09, 0x20, 0xF6, 0xE7, 0x7F],
        &[0x01, 0x20, 0xF6, 0xE7, 0x7F],
    );
    check(
        patch_twl_logo_checks,
        &[0xC0, 0x30, 0x06, 0xF0, 0x09, 0x09],
        &[0xC0, 0x30, 0x00, 0x20, 0x00, 0x00],
    );
    check(
        patch_twl_whitelist_checks,
        &[0x22, 0x00, 0x20, 0x30, 0x09, 0x09, 0x09, 0x09],
        &[0x22, 0x00, 0x20, 0x30, 0x00, 0x20, 0x00, 0x00],
    );
    check(
        patch_old_twl_flashcart_checks,
        &[6, 0xF0, 0xA0, 0xFD, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9],
        &[1, 0x20, 0, 0, 9, 9, 9, 9, 9, 9, 9, 9, 1, 0x20, 0, 0],
    );
    check(
        patch_twl_sha_checks,
        &[0x10, 0xB5, 0x14, 0x22],
        &[0x01, 0x20, 0x70, 0x47],
    );
    check(
        patch_agb_boot_splash,
        &[0x00, 0x00, 0x01, 0xEF],
        &[0x00, 0x00, 0x26, 0xEF],
    );
}

#[test]
fn kernel9_words() {
    let mut code = [[0x11; 0x34].as_slice(), &[0x00, 0x20, 0x92, 0x15]].concat();
    assert_eq!(patch_panic(&mut code), Ok(()));
    assert_eq!(code[..4], 0xE12F_FF7Eu32.to_le_bytes());

    for (developer, value) in [(false, 1), (true, 0)] {
        let mut code = [0x01, 0x10, 0xA0, 0x13];
        assert_eq!(patch_unitinfo_value(&mut code, developer), Ok(()));
        assert_eq!(code, [value, 0x10, 0xA0, 0xE3]);
    }
}

#[test]
fn missing_checks_are_fine_in_unknown_versions() {
    let known = FirmVersion(0x64);
    let mut code = [0x11; 0x40];
    assert_eq!(
        patch_title_version_checks(&mut code, known),
        Err(PatchError)
    );
    assert_eq!(patch_ticket_wrapper(&mut code, known), Err(PatchError));
    assert_eq!(
        patch_title_version_checks(&mut code, FirmVersion::UNKNOWN),
        Ok(())
    );
    assert_eq!(
        patch_ticket_wrapper(&mut code, FirmVersion::UNKNOWN),
        Ok(())
    );

    // Without the new checks, an unknown version can still have the old ones.
    code[8..12].copy_from_slice(&[0x06, 0xF0, 0xA0, 0xFD]);
    assert_eq!(
        patch_twl_flashcart_checks(&mut code, known),
        Err(PatchError)
    );
    assert_eq!(
        patch_twl_flashcart_checks(&mut code, FirmVersion::UNKNOWN),
        Ok(())
    );
    assert_eq!(code[8..12], [0x01, 0x20, 0, 0]);
}

#[test]
fn new_flashcart_checks() {
    let mut code = [0x11; 0x24];
    code[..4].copy_from_slice(&[0x25, 0x20, 0x00, 0x0E]);
    assert_eq!(
        patch_twl_flashcart_checks(&mut code, FirmVersion(0x20)),
        Ok(())
    );
    let mut expected = [0x11; 0x24];
    expected[..3].copy_from_slice(&[0x25, 0x20, 0x00]);
    for call in [3, 15, 27] {
        expected[call..call + 4].copy_from_slice(&[0x01, 0x20, 0, 0]);
    }
    assert_eq!(code, expected);
}

#[test]
fn title_versions() {
    let mut code = [0xFF, 0x00, 0x00, 0x02, 1, 2, 3, 4, 5, 6];
    assert_eq!(
        patch_title_version_checks(&mut code, FirmVersion(0x52)),
        Ok(())
    );
    assert_eq!(code, [0xFF, 0, 0, 0, 0, 0, 0, 0, 0, 6]);
}

#[test]
fn ticket_wrapper_calls_forwards_and_backwards() {
    const CLEAR: [u8; 12] = [
        0x00, 0x20, 0xA0, 0xE3, 0x04, 0x00, 0x51, 0xE3, 0x07, 0x00, 0x00, 0x3A,
    ];
    const CALL: [u8; 4] = [0x20, 0x21, 0xA6, 0xA8];
    for (clear, call, expected) in [
        (0x100, 0x20, [0x00, 0xF0, 0x6C, 0xE8]),
        (0x20, 0x100, [0xFF, 0xF7, 0x8C, 0xEF]),
    ] {
        let mut code = [0x11; 0x140];
        code[clear..clear + 12].copy_from_slice(&CLEAR);
        code[call..call + 4].copy_from_slice(&CALL);
        assert_eq!(patch_ticket_wrapper(&mut code, FirmVersion(0x64)), Ok(()));
        assert_eq!(code[call + 4..call + 8], expected);
    }
}

#[test]
fn firmware_launches() {
    let mut process9 = [0x11; 0x100];
    // blx to 0x20 bytes before.
    process9[0x40..0x44].copy_from_slice(&0xFAFF_FFF6u32.to_le_bytes());
    process9[0x53..0x57].copy_from_slice(&[0xE2, 0x20, 0x20, 0x90]);
    let patch = LaunchPatch {
        code: &[0xAA; 0x40],
        open_offset: 0x10,
        path_offset: 0x20,
    };
    let path: Vec<u16> = "nand:\0ignored".encode_utf16().collect();
    let result = patch_firmware_launches(&mut process9, 0x0802_8000, &patch, &path);
    assert_eq!(result, Ok(()));
    let mut expected = [0x11; 0x100];
    expected[0x40..0x80].fill(0xAA);
    expected[0x50..0x54].copy_from_slice(&0x0802_8021u32.to_le_bytes());
    expected[0x60..0x6C].copy_from_slice(b"n\0a\0n\0d\0:\0\0\0");
    assert_eq!(process9, expected);

    let path = [u16::from(b'x'); 81];
    let result = patch_firmware_launches(&mut process9, 0, &patch, &path);
    assert_eq!(result, Err(PatchError));
}

fn code(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|word| word.to_le_bytes()).collect()
}

/// Offsets and values of all words that differ.
fn changes(before: &[u8], after: &[u8]) -> Vec<(usize, u32)> {
    let words = |code: &[u8]| -> Vec<u32> {
        let words = code.as_chunks().0.iter();
        words.map(|word| u32::from_le_bytes(*word)).collect()
    };
    let (before, after) = (words(before), words(after));
    let pairs = before.iter().zip(&after).enumerate();
    pairs
        .filter(|(_, (before, after))| before != after)
        .map(|(index, (_, after))| (4 * index, *after))
        .collect()
}

#[test]
fn exception_vectors_of_kernel9() {
    let original = code(&[
        0xE580_1000, // str r1, [r0]
        0xE580_2004, // str r2, [r0, #4]
        0xE580_1008, // str r1, [r0, #8]
        0x0000_1C40,
        0xE5A0_3004, // str r3, [r0, #4]!
        0xE580_4008, // str r4, [r0, #8]
        0xE500_5004, // str r5, [r0, #-4]
        0xE3A0_1040, // mov r1, #0x40
        0xE580_2004,
    ]);
    let mut kernel = original.clone();
    assert_eq!(patch_exception_handlers(&mut kernel), Ok(()));
    let expected = [
        (0x10, 0xE580_3004),
        (0x14, 0xE1A0_0000),
        (0x18, 0xE580_5000),
    ];
    assert_eq!(changes(&original, &kernel), expected);

    // Without the end of the code.
    let mut kernel = original[..0x1C].to_vec();
    assert_eq!(patch_exception_handlers(&mut kernel), Err(PatchError));
}

#[test]
fn supervisor_break_of_kernel9() {
    let mut words = vec![0xE1A0_1111; 0x60];
    words[2] = 0xE14F_E000;
    words[5] = 0;
    words[5 + 0x3C] = 0x0800_6900;
    let original = code(&words);
    let mut kernel = original.clone();
    assert_eq!(
        patch_supervisor_break(&mut kernel, 0x0800_6800),
        Ok(0x0800_6900)
    );
    let expected = [(0x100, 0xE1A0_800D), (0x104, 0xE12F_FF7F)];
    assert_eq!(changes(&original, &kernel), expected);
}

const KERNEL11_BASE: u32 = 0xFFF2_0000;

/// The parts of the ARM11 kernel that the patches touch, at made-up places.
fn kernel11() -> Vec<u8> {
    let mut words = vec![0x1111_1111; 0x800];
    let mut put = |offset: usize, values: &[u32]| {
        words[offset / 4..][..values.len()].copy_from_slice(values);
    };
    // Code of the vectors for undefined instructions, system calls and aborts.
    for vector in 1..5 {
        put(
            0x20 * vector,
            &[
                0x1111_1111,
                0x1111_1111,
                KERNEL11_BASE + 0xC00 * vector as u32,
            ],
        );
    }
    let handler = 0x100;
    put(
        0x40,
        &[0x1111_1111, 0x1111_1111, KERNEL11_BASE + handler as u32],
    );
    let table = handler + 0x10;
    put(table, &[0]);
    put(table + 4, &[KERNEL11_BASE + 0x400]);
    put(table + 4 * 0x60, &[KERNEL11_BASE + 0x480]);
    put(table + 4 * 0x7C, &[KERNEL11_BASE + 0x4A0]);
    // ControlMemory and its caller.
    put(0x414, &[0xEB00_0009]);
    put(0x440, &[0xE92D_4FF0, 0x1111_1111, 0xE24D_D014, 0x1111_1111]);
    put(0x450, &[0xE594_10BC, 0x1111_1111, 0xE351_0001, 0x13A0_5000]);
    put(0x488, &[0xE311_0001]);
    put(0x4A8, &[0xE5D0_0001, 0xE350_0000, 0x0A00_0007]);
    put(0x518, &[0xE244_0B02]);
    put(0x554, &[0xE5D4_2034, 0xE355_0000, 0x13A0_0080]);
    put(
        0x580,
        &[
            0xE352_0C03,
            0x0A00_0003,
            0x1111_1111,
            0xE352_0C03,
            0x0A00_0003,
        ],
    );
    // Hooks.
    put(0x600, &[0xE3A0_C202, 0xE58C_00FF]);
    put(0x620, &[0xE5A4_0008, 0xE080_1002, 0xE584_1008]);
    put(
        0x640,
        &[
            0xF108_0080,
            0x1111_1111,
            0xE1A0_0000,
            0xE320_F003,
            0xEAFF_FFFD,
        ],
    );
    // The page with the vectors.
    let page = 0x1000;
    for vector in 1..5u32 {
        let target = KERNEL11_BASE + 0x20 * vector;
        let distance = target.wrapping_sub(0xFFFF_0000 + 4 * vector + 8);
        put(
            page + 4 * vector as usize,
            &[0xEA00_0000 | distance >> 2 & 0xFF_FFFF],
        );
    }
    put(page + 0x2C, &[0xE59C_B000]);
    put(page + 0x80, &[0x0960_07F9]);
    put(page + 0x200, &[u32::MAX; 0x40]);
    code(&words)
}

#[test]
fn kernel11_extension() {
    let original = kernel11();
    let mut kernel = original.clone();
    let handlers = Kernel11::new(&mut kernel).unwrap().install_extension();
    let handler = |offset| KERNEL11_BASE + offset;
    let expected = [
        handler(0xC00),
        handler(0x100),
        handler(0x2400),
        handler(0x3000),
    ];
    assert_eq!(handlers, Ok(expected));
    let expected = [
        (0x28, 0x7000_0010),
        (0x48, 0x7000_0014),
        (0x68, 0x7000_0018),
        (0x88, 0x7000_001C),
        (0x600, 0xEB00_02FE),
        (0x628, 0xEB03_3EF6),
        (0x638, 0xEB03_3EF4),
        (0x658, 0xEB03_3EEE),
        (0x1200, 0xE51F_F004),
        (0x1204, 0x1800_0004),
        (0x1208, 0xE51F_F004),
        (0x120C, 0x7000_0000),
        (0x1210, 0xE51F_F004),
        (0x1214, 0x7000_0008),
        (0x1218, 0xE51F_F004),
        (0x121C, 0x7000_000C),
    ];
    assert_eq!(changes(&original, &kernel), expected);
}

#[test]
fn kernel11_patches() {
    let original = kernel11();
    let mut expected = vec![
        // ldr r1, [sp, #0x40]: nine registers, 0x14 bytes of variables, and 8.
        (0x450, 0xE59D_1040),
        (0x488, 0xE3B0_1001),
        (0x4B0, 0xE1A0_0000),
        (0x500, 0xE12F_FF7E),
        (0x540, 0xE51F_F004),
        (0x544, 0x7000_002C),
        (0x584, 0xEA00_0003),
        (0x590, 0xEA00_0003),
        (0x1084, 0x7000_0028),
    ];
    let mut kernel = original.clone();
    assert_eq!(Kernel11::new(&mut kernel).unwrap().patch(true), Ok(()));
    assert_eq!(changes(&original, &kernel), expected);

    expected.retain(|(offset, _)| !matches!(offset, 0x584 | 0x590));
    let mut kernel = original.clone();
    assert_eq!(Kernel11::new(&mut kernel).unwrap().patch(false), Ok(()));
    assert_eq!(changes(&original, &kernel), expected);
}

#[test]
fn new_3ds_kernel_without_core_checks() {
    let mut kernel = kernel11();
    kernel[0x580..0x594].fill(0x11);
    let end = kernel.len();
    assert_eq!(Kernel11::new(&mut kernel).unwrap().patch(true), Ok(()));
    assert_eq!(kernel.len(), end);
}

#[test]
fn module_loading() {
    let original = code(&[
        0xE200_0000,
        0x1157_0005,
        0xE59F_0000,
        0x1111_1111,
        0x1800_0000,
        0,
        0x4_0000,
        0xF2E1_A006,
        0,
        0x1111_1111,
    ]);
    let mut kernel = original.clone();
    let result = patch_module_loading(&mut kernel, 0x4_0000, 0x5_0001, 6);
    assert_eq!(result, Ok(()));
    let expected = [
        (0x4, 0x1157_0006),
        (0x14, 0x1805_0001),
        (0x18, 0x5_0200),
        (0x24, 0x0611_1111),
    ];
    assert_eq!(changes(&original, &kernel), expected);

    let original = code(&[0x0600_06C9, 9, 9, 0x4_0000 << 16, 4 | 9 << 16, 9, 9]);
    let mut kernel = original.clone();
    kernel[0xE..0x12].copy_from_slice(&0x4_0000u32.to_le_bytes());
    kernel[0x16..0x1A].copy_from_slice(&0x4_0000u32.to_le_bytes());
    assert_eq!(patch_legacy_module_loading(&mut kernel, 0x6_0000), Ok(()));
    assert_eq!(kernel[0xE..0x12], 0x6_0000u32.to_le_bytes());
    assert_eq!(kernel[0x16..0x1A], 0x6_0000u32.to_le_bytes());
}

#[test]
fn legacy_kernel11() {
    let first = code(&[
        0xE010_0000,
        0xFFFF_FFFF,
        0xB570_481D,
        0x1111_1111,
        0x2200_B570,
    ]);
    let second = code(&[0x1111_1111, 0x0100_021F, 1, 2, 0x4915_DB1F]);
    let (mut patched1, mut patched2) = (first.clone(), second.clone());
    assert_eq!(patch_legacy_kernel11(&mut patched1, &mut patched2), Ok(()));
    let expected = [(0x4, 0xFFFF_FDFE), (0xC, 0x1111_2001), (0x10, 0x2200_4770)];
    assert_eq!(changes(&first, &patched1), expected);
    let expected = [(0x8, 0xFFFF_0F00), (0xC, 0xFFFF_0F04), (0x10, 0x4915_E01A)];
    assert_eq!(changes(&second, &patched2), expected);
}

#[test]
fn prototypes() {
    let words = [0xE59F_1100, 0xE59F_5100, 1, 1, 1, 1, 1, 1, 0xE350_0000];
    let mut process9 = code(&words);
    let result = patch_prototype_nand_signature_check(&mut process9, Prototype::V238);
    assert_eq!(result, Ok(()));
    assert_eq!(changes(&code(&words), &process9), [(0x20, 0xE350_0002)]);
    let result = patch_prototype_nand_signature_check(&mut process9, Prototype::V243);
    assert_eq!(result, Err(PatchError));
}

#[test]
fn finds_process9() {
    let mut section = vec![0; 0x3000];
    let mut put = |offset: usize, value: u32| {
        section[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    };
    let ncch = 0x800;
    put(ncch + 0x100, u32::from_le_bytes(*b"NCCH"));
    put(ncch + 0x1A0, 5);
    put(ncch + 0x1A4, 0xB);
    put(ncch + 0x210, 0x0802_8000);
    let found = Process9::find(&section, None).unwrap();
    assert_eq!((found.code, found.address), (0x1400..0x2800, 0x0802_8000));

    // Prototypes count in bytes.
    section[ncch + 0x1A0..ncch + 0x1A8].copy_from_slice(&[0, 0xA, 0, 0, 0, 2, 0, 0]);
    let found = Process9::find(&section, Some(Prototype::V243)).unwrap();
    assert_eq!(found.code, 0x1200..0x1400);
    section[ncch + 0x100] = 0;
    assert_eq!(Process9::find(&section, None), Err(PatchError));
}
