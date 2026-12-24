// SPDX-License-Identifier: GPL-3.0-or-later
//! Turns the key file into constants. See the documentation of the crate.

use std::collections::BTreeMap;
use std::fmt::Write;
use std::{env, fs};

macro_rules! keys {
    ($($(#[$attribute:meta])* $name:ident: $size:literal,)*) => {
        const KEYS: &[(&str, usize)] = &[$((stringify!($name), $size)),*];
    };
}
include!("src/key_list.rs");

/// Panics never show what is in the file.
fn parse(text: &str) -> BTreeMap<&str, Vec<u8>> {
    let mut found = BTreeMap::new();
    for (number, line) in (1..).zip(text.lines()) {
        let line = line.split('#').next().unwrap().trim();
        if line.is_empty() {
            continue;
        }
        let (name, value) = line
            .split_once('=')
            .unwrap_or_else(|| panic!("line {number} of the key file has no `=`"));
        let (name, value) = (name.trim(), value.trim());
        let Some((name, size)) = KEYS.iter().find(|(known, _)| *known == name) else {
            panic!("line {number} of the key file has an unknown name");
        };
        let bytes: Option<Vec<u8>> = (0..value.len())
            .step_by(2)
            .map(|at| u8::from_str_radix(value.get(at..at + 2)?, 16).ok())
            .collect();
        match bytes {
            Some(bytes) if bytes.len() == *size => found.insert(*name, bytes),
            _ => {
                panic!("{name} in line {number} of the key file needs {size} bytes in hexadecimal")
            }
        };
    }
    found
}

fn main() {
    println!("cargo::rerun-if-env-changed=LUMA_KEYS");
    println!("cargo::rerun-if-changed=src/key_list.rs");
    let text = env::var_os("LUMA_KEYS").map(|path| {
        println!("cargo::rerun-if-changed={}", path.display());
        fs::read_to_string(path).expect("cannot read the file in LUMA_KEYS")
    });
    let found = text.as_deref().map(parse).unwrap_or_default();
    let mut output = String::new();
    for (name, size) in KEYS {
        let value = found.get(name);
        if text.is_some() && value.is_none() {
            println!("cargo::warning=the key file has no {name}");
        }
        // `Some([1, 2])` has the type of the constant, because `parse` has checked the size.
        writeln!(
            output,
            "pub const {name}: Option<[u8; {size}]> = {value:?};"
        )
        .unwrap();
    }
    let directory = env::var("OUT_DIR").unwrap();
    fs::write(format!("{directory}/key_values.rs"), output).unwrap();
}
