// SPDX-License-Identifier: MIT
// Copyright (c) 2016-2025 AuroraWright, TuxSH
//! The settings that the loader shares with `pm` and Rosalina.

use core::ptr;

use luma_abi::shared_config::{ADDRESS, SharedConfig};

fn page() -> *mut SharedConfig {
    ptr::with_exposed_provenance_mut(ADDRESS as usize)
}

/// Has homebrew start in the place of `title`.
pub fn initialize(title: u64) {
    let config = SharedConfig {
        homebrew_title: title,
        selected_homebrew_title: title,
        use_homebrew_loader: 1,
        _padding: [0; 7],
    };
    // SAFETY: the RSF of this module makes the page writable, and Luma3DS owns this part of it.
    unsafe { page().write_volatile(config) };
}

/// Whether homebrew starts in the place of `title` now.
#[doc(alias = "hbldrIs3dsxTitle")]
pub fn is_homebrew_title(title: u64) -> bool {
    /// Bits that Process9 ignores too.
    const PLATFORM_BITS: u64 = 0xF000_0000;

    // SAFETY: the kernel maps the page readable into every process.
    let config = unsafe { page().read_volatile() };
    config.use_homebrew_loader != 0 && (title ^ config.homebrew_title) & !PLATFORM_BITS == 0
}
