// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2020 Aurora Wright, TuxSH
//! Builds the programs and packs them into `boot.firm`.
//!
//! ```text
//! luma-pack [output]                          boot.firm in the current folder without an output
//! luma-pack release <boot.3dsx> <cacert.pem>  Also make the archive for the SD card
//! luma-pack keys --from <Luma3DS> <output>    Make the file for LUMA_KEYS from the source code
//! ```

#![forbid(unsafe_code)]

mod check;
mod keys;
mod release;

use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::{env, fs};

use firmtool::{Builder, CopyMethod, Keys, Kind};
use makerom::code::{Layout, Source};
use makerom::{KeySet, Rsf, ncch};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
/// Lets a debugger find the callers without the debug information.
const FRAMES: &str = "target.armv6k-nintendo-3ds.rustflags=['-Cforce-frame-pointers=yes']";
/// In the order in which the kernel starts them.
const MODULES: [&str; 5] = ["loader", "sm", "pm", "pxi", "rosalina"];
/// The first stage moves the modules from here to where the firmware expects them.
const MODULES_ADDRESS: u32 = 0x1818_0000;

fn main() -> ExitCode {
    let arguments: Vec<PathBuf> = env::args_os().skip(1).map(PathBuf::from).collect();
    let result = match arguments.as_slice() {
        [command, from, source, output] if command == "keys" && from == "--from" => {
            write_keys(source, output)
        }
        [command, menu, certificates] if command == "release" => write_release(menu, certificates),
        [] => pack("boot.firm".as_ref()).map(drop),
        [output] if output != "keys" && output != "release" => pack(output).map(drop),
        _ => Err("usage: luma-pack [output]\n       \
                  luma-pack release <boot.3dsx> <cacert.pem>\n       \
                  luma-pack keys --from <Luma3DS> <output>"
            .into()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::FAILURE
        }
    }
}

fn write_keys(source: &Path, output: &Path) -> Result<()> {
    let text = String::from_utf8(read(&source.join(keys::SOURCE))?)?;
    write(output, keys::collect(&text)?.as_bytes())
}

/// Makes `boot.firm` and the archive in the current folder.
fn write_release(menu: &Path, certificates: &Path) -> Result<()> {
    let (menu_file, certificates) = (read(menu)?, read(certificates)?);
    if !menu_file.starts_with(b"3DSX") {
        return Err(format!("{}: not a 3DSX file", menu.display()).into());
    }
    let firm = pack("boot.firm".as_ref())?;
    // Without a tag this fails, and the name has no version.
    let revision = Command::new("git")
        .current_dir(ROOT)
        .args(["describe", "--tags", "--match", "v[0-9]*", "--abbrev=8"])
        .output()?;
    let name = release::name(String::from_utf8(revision.stdout)?.trim());
    let archive = release::archive(&menu_file, &certificates, &firm)?;
    write(name.as_ref(), &archive)?;
    println!("{name}: {} bytes", archive.len());
    Ok(())
}

fn is_set(variable: &str) -> bool {
    env::var_os(variable).is_some_and(|value| value == "1")
}

fn pack(output: &Path) -> Result<Vec<u8>> {
    for programs in ["arm9", "arm11", "k11", "sysmodules"] {
        build(programs, &["--release"])?;
    }
    let is_for_gdb = is_set("BUILD_FOR_GDB");
    if is_for_gdb {
        build("sysmodules", &["--profile", "gdb", "--config", FRAMES])?;
    }

    let target = Path::new(ROOT).join(env::var_os("CARGO_TARGET_DIR").unwrap_or("target".into()));
    let program = |triple: &str, name: &str| read(&target.join(triple).join(name));
    let mut modules = Vec::new();
    let is_for_exploits = is_set("BUILD_FOR_EXPLOIT_DEV");
    for name in &MODULES[..if is_for_exploits { 1 } else { MODULES.len() }] {
        // Rosalina has the debugger and cannot stop itself.
        let profile = if is_for_gdb && *name != "rosalina" {
            "gdb"
        } else {
            "release"
        };
        let elf = program("armv6k-nintendo-3ds", &format!("{profile}/luma-{name}.elf"))?;
        let rsf = read(format!("{ROOT}/programs/luma-{name}/{name}.rsf").as_ref())?;
        modules.extend(module(&elf, &rsf).map_err(|error| format!("{name}: {error}"))?);
    }
    let arm9 = program("armv5te-none-eabi", "release/luma-arm9")?;
    let arm11 = program("armv6-none-eabi", "release/luma-arm11")?;
    let k11_extension = program("armv6-none-eabi", "release/luma-k11-extension")?;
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
    if let Some(path) = firmtool::keys::default_path().filter(|path| path.exists()) {
        let keys = Keys::parse(&String::from_utf8_lossy(&read(&path)?))?;
        firm.signature(*keys.signature(Kind::NandRetail)?);
    }
    let firm = firm.build()?.to_bytes();
    write(output, &firm)?;
    println!("{}: {} bytes", output.display(), firm.len());

    let file = env::var_os("LUMA_KEYS")
        .map(|path| read(Path::new(&path)))
        .transpose()?;
    let file = file.as_deref().map(String::from_utf8_lossy);
    let missing = keys::missing_functions(file.as_deref());
    if !missing.is_empty() {
        println!(
            "LUMA_KEYS has not all keys, so these do not work and show an error on the console:"
        );
        for function in missing {
            println!("  {function}");
        }
    }
    Ok(firm)
}

fn write(path: &Path, content: &[u8]) -> Result<()> {
    fs::write(path, content).map_err(|error| format!("{}: {error}", path.display()).into())
}

fn read(path: &Path) -> Result<Vec<u8>> {
    fs::read(path).map_err(|error| format!("{}: {error}", path.display()).into())
}

fn build(programs: &str, options: &[&str]) -> Result<()> {
    let status = Command::new(env::var_os("CARGO").unwrap_or("cargo".into()))
        .current_dir(ROOT)
        .arg(format!("build-{programs}"))
        .args(options)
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
