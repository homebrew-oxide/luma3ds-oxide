// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2020 Aurora Wright, TuxSH
//! Requests of the first stage to its helper on the ARM11.
//!
//! The ARM9 writes the arguments to [`PARAMETERS_ADDRESS`] and an [`Operation`] to
//! [`OPERATION_ADDRESS`]. The helper stores [`Operation::Ready`] there when it is done.

use bytemuck::{Pod, Zeroable};

use crate::layout;

/// Behind the first instruction of the helper.
pub const OPERATION_ADDRESS: u32 = 0x1FF8_0004;
#[doc(alias = "ARM11_PARAMETERS_ADDRESS")]
pub const PARAMETERS_ADDRESS: u32 = 0x1FFF_F000;
/// Where the helper moves the code that waits for [`ENTRY_ADDRESS`].
pub const FIRMLAUNCH_STUB_ADDRESS: u32 = 0x1FFF_FC00;
/// The ARM9 stores the ARM11 entry point of the new firmware here.
pub const ENTRY_ADDRESS: u32 = 0x1FFF_FFFC;

#[doc(alias = "Arm11Operation")]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum Operation {
    /// Takes [`InitScreens`].
    #[doc(alias = "INIT_SCREENS")]
    InitScreens = 0,
    /// Takes two [`Framebuffers`].
    #[doc(alias = "SETUP_FRAMEBUFFERS")]
    SetupFramebuffers = 1,
    /// Takes [`Framebuffers`].
    #[doc(alias = "CLEAR_SCREENS")]
    ClearScreens = 2,
    /// Takes a byte that is not zero for the second pair.
    #[doc(alias = "SWAP_FRAMEBUFFERS")]
    SwapFramebuffers = 3,
    /// Takes the brightness as a `u32`.
    #[doc(alias = "UPDATE_BRIGHTNESS")]
    UpdateBrightness = 4,
    #[doc(alias = "DEINIT_SCREENS")]
    DeinitScreens = 5,
    #[doc(alias = "ZEROFILL_N3DS_ABL_REGISTERS")]
    ZeroFillBacklightRegisters = 6,
    #[doc(alias = "PREPARE_ARM11_FOR_FIRMLAUNCH")]
    PrepareForFirmlaunch = 7,
    #[doc(alias = "ARM11_READY")]
    Ready = 8,
}

impl Operation {
    pub const fn from_raw(value: u32) -> Option<Self> {
        Some(match value {
            0 => Self::InitScreens,
            1 => Self::SetupFramebuffers,
            2 => Self::ClearScreens,
            3 => Self::SwapFramebuffers,
            4 => Self::UpdateBrightness,
            5 => Self::DeinitScreens,
            6 => Self::ZeroFillBacklightRegisters,
            7 => Self::PrepareForFirmlaunch,
            8 => Self::Ready,
            _ => return None,
        })
    }
}

/// Physical addresses of the images on the screens.
#[doc(alias = "fb")]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Pod, Zeroable)]
#[repr(C)]
pub struct Framebuffers {
    pub top_left: u32,
    pub top_right: u32,
    pub bottom: u32,
}
layout!(Framebuffers, 0xC, { top_left: 0x0, top_right: 0x4, bottom: 0x8 });

/// Both pairs of images of the first stage. Chainloaded payloads get the first one.
#[doc(alias = "fbs")]
pub const FRAMEBUFFERS: [Framebuffers; 2] = [
    Framebuffers {
        top_left: 0x1830_0000,
        top_right: 0x1830_0000,
        bottom: 0x1834_6500,
    },
    Framebuffers {
        top_left: 0x1840_0000,
        top_right: 0x1840_0000,
        bottom: 0x1844_6500,
    },
];

/// Argument of [`Operation::InitScreens`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Pod, Zeroable)]
#[repr(C)]
pub struct InitScreens {
    pub brightness: u32,
    pub framebuffers: [Framebuffers; 2],
}
layout!(InitScreens, 0x1C, { brightness: 0x0, framebuffers: 0x4 });

pub const SCREEN_TOP_WIDTH: u32 = 400;
pub const SCREEN_BOTTOM_WIDTH: u32 = 320;
pub const SCREEN_HEIGHT: u32 = 240;
/// Bytes of a top image, with three bytes for each pixel.
#[doc(alias = "SCREEN_TOP_FBSIZE")]
pub const SCREEN_TOP_SIZE: u32 = 3 * SCREEN_TOP_WIDTH * SCREEN_HEIGHT;
/// Bytes of a bottom image, with three bytes for each pixel.
#[doc(alias = "SCREEN_BOTTOM_FBSIZE")]
pub const SCREEN_BOTTOM_SIZE: u32 = 3 * SCREEN_BOTTOM_WIDTH * SCREEN_HEIGHT;

const _: () = assert!(FRAMEBUFFERS[0].top_left + SCREEN_TOP_SIZE == FRAMEBUFFERS[0].bottom);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn operations_convert_both_ways() {
        for value in 0..9 {
            assert_eq!(Operation::from_raw(value).unwrap() as u32, value);
        }
        assert_eq!(Operation::from_raw(9), None);
    }
}
