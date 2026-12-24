// SPDX-License-Identifier: GPL-3.0-or-later
use std::path::Path;
use std::process::Command;

/// What a git command prints, without the end of the line. `None` if it fails.
fn git(arguments: &[&str]) -> Option<String> {
    let output = Command::new("git").args(arguments).output().ok()?;
    let text = String::from_utf8(output.stdout).ok()?;
    output.status.success().then(|| text.trim().to_owned())
}

fn main() {
    println!("cargo::rerun-if-changed=arm9.ld");
    // Commits, checkouts and tags change these.
    for file in ["logs/HEAD", "refs/tags", "packed-refs"] {
        // Cargo would run this every time for a missing file.
        if let Some(path) = git(&["rev-parse", "--git-path", file])
            && Path::new(&path).exists()
        {
            println!("cargo::rerun-if-changed={path}");
        }
    }
    let commit = git(&["rev-parse", "--short=8", "HEAD"]).unwrap_or("0".into());
    println!("cargo::rustc-env=LUMA_COMMIT_HASH={commit}");
    let is_release = git(&["describe", "--tags", "--match", "v[0-9]*", "--exact-match"]).is_some();
    println!("cargo::rustc-env=LUMA_IS_RELEASE={is_release}");

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("none") {
        let dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();
        println!("cargo::rustc-link-arg-bins=-T{dir}/arm9.ld");
        println!("cargo::rustc-link-arg-bins=--nmagic");
        // Tells the packing tool what the code in the ITCM refers to.
        println!("cargo::rustc-link-arg-bins=--emit-relocs");
    }
}
