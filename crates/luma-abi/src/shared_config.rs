// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! Settings that the system modules share while the system runs.

use bytemuck::{Pod, Zeroable};

use crate::layout;

/// Virtual address of [`SharedConfig`], inside the shared page of the kernel.
#[doc(alias = "Luma_SharedConfig")]
pub const ADDRESS: u32 = 0x1FF8_1000 + 0x800;

/// Only system modules of Luma3DS may use it. All modules read and write it at the same time.
#[doc(alias = "LumaSharedConfig")]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Pod, Zeroable)]
#[repr(C)]
pub struct SharedConfig {
    /// Title that the homebrew launcher replaces right now.
    #[doc(alias = "hbldr_3dsx_tid")]
    pub homebrew_title: u64,
    /// Title that it replaces once the running application has ended.
    #[doc(alias = "selected_hbldr_3dsx_tid")]
    pub selected_homebrew_title: u64,
    /// Not zero if the loader hands these titles to `hb:ldr`. It goes back to one by itself.
    #[doc(alias = "use_hbldr")]
    pub use_homebrew_loader: u8,
    #[doc(hidden)]
    pub _padding: [u8; 7],
}
layout!(SharedConfig, 0x18, {
    homebrew_title: 0x0, selected_homebrew_title: 0x8, use_homebrew_loader: 0x10,
});
