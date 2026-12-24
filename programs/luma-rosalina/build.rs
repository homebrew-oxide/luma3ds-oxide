// SPDX-License-Identifier: GPL-3.0-or-later
fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    // Programs use the usual address, and this module maps memory of theirs at the same place.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("horizon") {
        println!("cargo::rustc-link-arg-bins=--section-start=.text=0x14000000");
    }
}
