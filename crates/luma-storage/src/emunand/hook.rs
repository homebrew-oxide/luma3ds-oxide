// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! The hooks that run inside of the patched firmware. Other computers do not have them.

/// Addresses of the hooks.
pub(super) struct Hooks {
    #[doc(alias = "emunandPatch")]
    pub released: u32,
    #[doc(alias = "emunandProtoPatch")]
    pub v243: u32,
    /// Also for version 236.
    #[doc(alias = "emunandProtoPatch238")]
    pub v238: u32,
    #[doc(alias = "emunandProtoPatch1200")]
    pub v1200: u32,
    #[doc(alias = "emunandProtoCidPatch")]
    pub identification: u32,
    #[doc(alias = "emunandProtoCidPatch1200")]
    pub identification_v1200: u32,
}

/// What the hooks need to know.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub(super) struct Variables {
    /// Address of the object for the SD card in Process9.
    #[doc(alias = "emunandPatchSdmmcStructPtr")]
    pub driver: u32,
    #[doc(alias = "emunandPatchNandOffset")]
    pub offset: u32,
    #[doc(alias = "emunandPatchNcsdHeaderOffset")]
    pub header: u32,
    #[doc(alias = "emunandPatchNandCid")]
    pub identification: [u8; 16],
}

#[cfg(all(target_os = "none", target_arch = "arm"))]
mod linked {
    use super::{Hooks, Variables};

    core::arch::global_asm!(include_str!("hook.s"), options(raw));

    unsafe extern "C" {
        static luma_emunand_released: u8;
        static luma_emunand_v243: u8;
        static luma_emunand_v238: u8;
        static luma_emunand_v1200: u8;
        static luma_emunand_identify: u8;
        static luma_emunand_identify_v1200: u8;
        static mut luma_emunand_variables: Variables;
    }

    impl Hooks {
        pub fn linked() -> Self {
            let address = |hook: *const u8| hook.addr() as u32;
            Self {
                released: address(&raw const luma_emunand_released),
                v243: address(&raw const luma_emunand_v243),
                v238: address(&raw const luma_emunand_v238),
                v1200: address(&raw const luma_emunand_v1200),
                identification: address(&raw const luma_emunand_identify),
                identification_v1200: address(&raw const luma_emunand_identify_v1200),
            }
        }
    }

    impl Variables {
        pub fn store(self) {
            // SAFETY: the variables belong to this module, and the hooks that read them only run
            // in the firmware, after this program.
            unsafe { (&raw mut luma_emunand_variables).write_volatile(self) }
        }
    }

    pub fn clear_nand_header() {
        const HEADER: usize = 0x01FF_B900;
        let header = core::ptr::with_exposed_provenance_mut::<[u32; 0x80]>(HEADER);
        // SAFETY: the boot ROM left the header in a part of the ITCM that this program does not use
        // for anything else.
        unsafe { header.write_volatile([0; 0x80]) }
    }
}

#[cfg(not(all(target_os = "none", target_arch = "arm")))]
mod linked {
    use super::{Hooks, Variables};

    impl Hooks {
        /// Addresses for tests. There is nothing.
        pub fn linked() -> Self {
            Self {
                released: 0x01FF_8100,
                v243: 0x01FF_8200,
                v238: 0x01FF_8300,
                v1200: 0x01FF_8400,
                identification: 0x01FF_8500,
                identification_v1200: 0x01FF_8600,
            }
        }
    }

    impl Variables {
        pub fn store(self) {}
    }

    pub fn clear_nand_header() {}
}

pub(super) use linked::clear_nand_header;
