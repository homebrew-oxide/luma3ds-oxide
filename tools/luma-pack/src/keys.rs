// SPDX-License-Identifier: GPL-3.0-or-later
//! The file with the keys for `LUMA_KEYS`.
//!
//! This repository has none of them. The source code of Luma3DS has all in `crypto.c`, as arrays
//! and as numbers.

use std::fmt::Write;

use crate::Result;

/// The file with all keys, from the folder of the source code.
pub const SOURCE: &str = "arm9/source/crypto.c";

macro_rules! keys {
    ($($(#[$attribute:meta])* $name:ident: $size:literal,)*) => {
        /// Names and sizes.
        const KEYS: &[(&str, usize)] = &[$((stringify!($name), $size)),*];
    };
}
include!("../../../crates/luma-crypto/src/key_list.rs");

enum Place {
    /// One of the keys in an array.
    Array(&'static str, usize),
    /// Numbers of the same size behind these texts.
    Numbers(&'static [&'static str]),
}

fn place(name: &str) -> Option<Place> {
    use Place::{Array, Numbers};
    Some(match name {
        "secret_key_1_retail" => Array("key1s", 0),
        "secret_key_1_dev" => Array("key1s", 1),
        "secret_key_2_retail" => Array("key2s", 0),
        "secret_key_2_dev" => Array("key2s", 1),
        "common_key_y_1" => Array("keyY0x3D", 0),
        "key_y_0x05" => Array("keyY0x5", 0),
        "key_y_0x24" => Array("keyY0x24", 0),
        "key_x_0x25_retail" => Array("keyX0x25s", 0),
        "key_x_0x25_dev" => Array("keyX0x25s", 1),
        "key_y_0x2f_retail" => Array("keyY0x2Fs", 0),
        "key_y_0x2f_dev" => Array("keyY0x2Fs", 1),
        "key_x_0x18_source" => Array("keyBlocks", 0),
        "key_x_0x19_source" => Array("keyBlocks", 1),
        "twl_key_y_2_dev" => Array("key2YDev", 0),
        "twl_key_y_3_dev" => Array("key3YDev", 0),
        "twl_key_x_3_dev" => Numbers(&["k3X[1] = 0x", "k3X[2] = 0x"]),
        "twl_key_y_3_retail_end" => Numbers(&["last3YWord = 0x"]),
        "twl_console_id_mask" => Numbers(&["0x01FFB808 ^ 0x"]),
        _ => return None,
    })
}

/// Makes the file from the text of [`SOURCE`]. The errors never show a value.
pub fn collect(source: &str) -> Result<String> {
    let mut output =
        "# Made by `cargo pack keys`. Keep this file out of every repository.\n".to_owned();
    for &(name, size) in KEYS {
        let key = place(name).and_then(|place| match place {
            Place::Array(array, index) => find_in_array(source, array, index, size),
            Place::Numbers(texts) => {
                let numbers = texts
                    .iter()
                    .map(|text| find_number(source, text, size / texts.len()));
                Some(numbers.collect::<Option<Vec<_>>>()?.concat())
            }
        });
        let key = key.ok_or_else(|| format!("{name} is not where it should be in {SOURCE}"))?;
        write!(output, "{name} = ")?;
        for byte in key {
            write!(output, "{byte:02x}")?;
        }
        output += "\n";
    }
    Ok(output)
}

fn find_in_array(source: &str, name: &str, index: usize, size: usize) -> Option<Vec<u8>> {
    let start = format!("{name}[");
    let definition = source.match_indices(&start).find_map(|(at, _)| {
        let (statement, _) = source[at..].split_once(';')?;
        // Another array in the same statement may have the value.
        let (sizes, value) = statement.split_once('=')?;
        let is_whole_name = !source[..at].ends_with(|before: char| before.is_ascii_alphanumeric());
        (is_whole_name && !sizes.contains([',', '('])).then_some(value)
    })?;
    let mut depth = 0;
    let end = definition.find(|character| {
        depth += i32::from(character == '{') - i32::from(character == '}');
        character == '}' && depth == 0
    })?;
    let numbers = definition[..end].split("0x").skip(1);
    let bytes = numbers.map(|text| u8::from_str_radix(text.get(..2)?, 16).ok());
    let bytes = bytes.collect::<Option<Vec<u8>>>()?;
    let mut keys = bytes.chunks_exact(size);
    // With a byte too few or too many, the keys behind it would be wrong.
    let is_whole = keys.remainder().is_empty();
    keys.nth(index).filter(|_| is_whole).map(<[u8]>::to_vec)
}

/// The bytes of a number in the order of the console.
fn find_number(source: &str, before: &str, size: usize) -> Option<Vec<u8>> {
    let (_, number) = source.split_once(before)?;
    let end = number.find(|character: char| !character.is_ascii_hexdigit())?;
    let number = u64::from_str_radix(&number[..end], 16).ok()?;
    let bytes = number.to_le_bytes();
    let (bytes, rest) = bytes.split_at(size);
    rest.iter().all(|&byte| byte == 0).then(|| bytes.to_vec())
}

/// What will not work with the keys in `file`, or without a file.
pub fn missing_functions(file: Option<&str>) -> Vec<&'static str> {
    let names = file
        .unwrap_or_default()
        .lines()
        .filter_map(|line| line.split_once('='));
    let names: Vec<&str> = names.map(|(name, _)| name.trim()).collect();
    let is_missing = |name: &str| !names.contains(&name);
    let mut found = Vec::new();
    if KEYS
        .iter()
        .any(|(name, _)| name.starts_with("secret_key") && is_missing(name))
    {
        found.push("firmware of the New 3DS (secret_key_1_* and secret_key_2_*)");
    }
    if is_missing("common_key_y_1") {
        found.push("encrypted firmware files on the SD card (common_key_y_1)");
    }
    let is_for_slots = |name: &str| name != "common_key_y_1";
    if KEYS
        .iter()
        .any(|(name, _)| is_for_slots(name) && is_missing(name))
    {
        found.push(
            "a start by the boot ROM, from FIRM0, FIRM1 or a flashcart (all but common_key_y_1)",
        );
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Laid out like the original, with made-up values.
    fn source() -> String {
        let key = |seed: u8| {
            let bytes: Vec<String> = (0..16)
                .map(|index| format!("0x{:02X}", seed + index))
                .collect();
            format!("{{{}}}", bytes.join(", "))
        };
        let pair = |seed| format!("{{\n    {},\n    {}\n}}", key(seed), key(seed + 0x10));
        format!(
            "static const u8 key1s[2][AES_BLOCK_SIZE] = {},\n key2s[2][AES_BLOCK_SIZE] = {};\n\
             const u8 keyY0x3D[AES_BLOCK_SIZE] = {};\n aes_setkey(0x3D, keyY0x3D, AES_KEYY);\n\
             u64 id = (0x80000000ULL | (*(vu64 *)0x01FFB808 ^ 0x102030405060708ULL));\n\
             const u8 key2YDev[AES_BLOCK_SIZE] = {},\n key3YDev[AES_BLOCK_SIZE] = {};\n\
             k3X[0] = (u32)id;\n k3X[1] = 0x11223344;\n k3X[2] = 0x55667788;\n\
             u32 last3YWord = 0xA1B2C3D4;\n k3X[1] = *(vu32 *)0x01FFD3A8;\n\
             const u8 keyY0x24[AES_BLOCK_SIZE] = {};\n\
             const u8 keyX0x25s[2][AES_BLOCK_SIZE] = {},\n keyY0x2Fs[2][AES_BLOCK_SIZE] = {};\n\
             aes_setkey(0x25, keyX0x25s[ISDEVUNIT ? 1 : 0], AES_KEYX);\n\
             const u8 keyY0x5[AES_BLOCK_SIZE] =  {};\n\
             u8 keyBlocks[2][AES_BLOCK_SIZE] = {}, decKey[AES_BLOCK_SIZE];\n",
            pair(0),
            pair(0x20),
            key(0x40),
            key(0x41),
            key(0x42),
            key(0x43),
            pair(0x50),
            pair(0x70),
            key(0x44),
            pair(0x90),
        )
    }

    #[test]
    fn takes_every_key_from_its_place() {
        let file = collect(&source()).unwrap();
        let value = |name: &str| {
            let line = file
                .lines()
                .find_map(|line| line.strip_prefix(&format!("{name} = ")));
            line.unwrap().to_owned()
        };
        assert_eq!(file.lines().count(), 1 + KEYS.len());
        for (name, seed) in [
            ("secret_key_1_retail", 0),
            ("secret_key_1_dev", 0x10),
            ("secret_key_2_retail", 0x20),
            ("secret_key_2_dev", 0x30),
            ("common_key_y_1", 0x40),
            ("twl_key_y_2_dev", 0x41),
            ("twl_key_y_3_dev", 0x42),
            ("key_y_0x24", 0x43),
            ("key_x_0x25_retail", 0x50),
            ("key_x_0x25_dev", 0x60),
            ("key_y_0x2f_retail", 0x70),
            ("key_y_0x2f_dev", 0x80),
            ("key_y_0x05", 0x44),
            ("key_x_0x18_source", 0x90),
            ("key_x_0x19_source", 0xA0),
        ] {
            let expected: String = (seed..seed + 16)
                .map(|byte: u8| format!("{byte:02x}"))
                .collect();
            assert_eq!(value(name), expected, "{name}");
        }
        assert_eq!(value("twl_key_x_3_dev"), "4433221188776655");
        assert_eq!(value("twl_key_y_3_retail_end"), "d4c3b2a1");
        assert_eq!(value("twl_console_id_mask"), "0807060504030201");
        assert!(missing_functions(Some(&file)).is_empty());
    }

    #[test]
    fn names_the_key_that_is_missing() {
        let error = collect(&source().replace("keyY0x24[", "other[")).unwrap_err();
        assert_eq!(
            error.to_string(),
            "key_y_0x24 is not where it should be in arm9/source/crypto.c"
        );
        let error = collect(&source().replace("0x9E, ", ""))
            .unwrap_err()
            .to_string();
        assert!(error.starts_with("key_x_0x18_source "), "{error}");
    }

    #[test]
    fn tells_what_needs_keys() {
        assert_eq!(missing_functions(None).len(), 3);
        let file = "secret_key_1_retail = 1\nsecret_key_1_dev = 1\nsecret_key_2_retail = 1\nsecret_key_2_dev = 1\n";
        let missing = missing_functions(Some(file));
        assert_eq!(missing.len(), 2);
        assert!(missing[0].starts_with("encrypted firmware files"));
    }
}
