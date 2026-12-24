// SPDX-License-Identifier: GPL-3.0-or-later
fn main() {
    println!("cargo::rerun-if-changed=arm9.ld");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("none") {
        let dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();
        println!("cargo::rustc-link-arg-bins=-T{dir}/arm9.ld");
        println!("cargo::rustc-link-arg-bins=--nmagic");
        // Tells the packing tool what the code in the ITCM refers to.
        println!("cargo::rustc-link-arg-bins=--emit-relocs");
    }
}
