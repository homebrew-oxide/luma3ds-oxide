// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2020 Aurora Wright, TuxSH
//! Builds the programs and packs them into `boot.firm`.
//!
//! The only argument is the path of the file, `boot.firm` in the current folder without one.

#![forbid(unsafe_code)]

mod check;

use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::{env, fs};

use firmtool::{Builder, CopyMethod, Keys, Kind, keys};
use makerom::code::{Layout, Source};
use makerom::{KeySet, Rsf, ncch};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// In the order in which the kernel starts them.
const MODULES: [&str; 5] = ["loader", "sm", "pm", "pxi", "rosalina"];
/// The first stage moves the modules from here to where the firmware expects them.
const MODULES_ADDRESS: u32 = 0x1818_0000;

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<()> {
    let output = env::args_os()
        .nth(1)
        .map_or("boot.firm".into(), PathBuf::from);
    let root = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
    for programs in ["arm9", "arm11", "k11", "sysmodules"] {
        build(root, programs)?;
    }

    let target = root.join(env::var_os("CARGO_TARGET_DIR").unwrap_or("target".into()));
    let program = |triple: &str, name: &str| read(&target.join(triple).join("release").join(name));
    let mut modules = Vec::new();
    let is_for_exploits = env::var_os("BUILD_FOR_EXPLOIT_DEV").is_some_and(|value| value == "1");
    for name in &MODULES[..if is_for_exploits { 1 } else { MODULES.len() }] {
        let elf = program("armv6k-nintendo-3ds", &format!("luma-{name}.elf"))?;
        let rsf = read(&root.join(format!("programs/luma-{name}/{name}.rsf")))?;
        modules.extend(module(&elf, &rsf).map_err(|error| format!("{name}: {error}"))?);
    }
    let arm9 = program("armv5te-none-eabi", "luma-arm9")?;
    let arm11 = program("armv6-none-eabi", "luma-arm11")?;
    let k11_extension = program("armv6-none-eabi", "luma-k11-extension")?;
    for elf in [&arm9, &arm11, &k11_extension] {
        check::segments(elf)?;
    }
    check::itcm(&arm9)?;

    let mut firm = Builder::new();
    firm.raw_section(&modules, MODULES_ADDRESS, CopyMethod::Xdma)?
        .elf_section(&arm11, CopyMethod::Xdma)?
        .elf_section(&arm9, CopyMethod::Ndma)?
        .elf_section(&k11_extension, CopyMethod::Xdma)?;
    // Loaders for homebrew do not check the signature.
    if let Some(path) = keys::default_path().filter(|path| path.exists()) {
        let keys = Keys::parse(&String::from_utf8_lossy(&read(&path)?))?;
        firm.signature(*keys.signature(Kind::NandRetail)?);
    }
    let firm = firm.build()?.to_bytes();
    fs::write(&output, &firm).map_err(|error| format!("{}: {error}", output.display()))?;
    println!("{}: {} bytes", output.display(), firm.len());
    Ok(())
}

fn read(path: &Path) -> Result<Vec<u8>> {
    fs::read(path).map_err(|error| format!("{}: {error}", path.display()).into())
}

fn build(root: &Path, programs: &str) -> Result<()> {
    let status = Command::new(env::var_os("CARGO").unwrap_or("cargo".into()))
        .current_dir(root)
        .args([&format!("build-{programs}"), "--release"])
        .status()?;
    if !status.success() {
        return Err(format!("cannot build {programs}").into());
    }
    Ok(())
}

/// Makes the NCCH of a system module. The kernel starts it from the firmware without a look at its
/// signatures, so any key pair will do.
fn module(elf: &[u8], rsf: &[u8]) -> makerom::Result<Vec<u8>> {
    let layout = Layout {
        no_code_padding: true,
        ..Layout::default()
    };
    let input = ncch::Input {
        code: Some((Source::Elf(elf), layout)),
        ..ncch::Input::default()
    };
    ncch::build(&input, &Rsf::parse(rsf, &[])?, &KeySet::default())
}
