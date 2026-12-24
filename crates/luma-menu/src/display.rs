// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2021 Aurora Wright, TuxSH
//! Registers of the GPU and the LCDs.
//!
//! They must not be used before `gsp` has started the hardware, see
//! [`System::has_service`](crate::system::System::has_service).
#![allow(unsafe_code)]

use luma_mmio::Reg;

/// The kernel extension maps all physical addresses here, without a cache.
#[doc(alias = "PA_PTR")]
pub(crate) const PHYSICAL: usize = 1 << 31;

/// # Safety
///
/// `address` must be the physical address of a register that is always there while `gsp` runs. No
/// value in it may change memory that belongs to a program.
#[doc(alias = "REG32")]
const unsafe fn register(address: usize) -> Reg<u32> {
    // SAFETY: forwarded to the caller. Only code on the console accesses the mapping.
    unsafe { Reg::new(PHYSICAL | address) }
}

/// One of the two screens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Panel {
    Top,
    Bottom,
}

/// The registers of one screen. The image addresses only tell what to show.
#[derive(Clone, Copy, Debug)]
pub struct ScreenRegisters {
    pub address_1: Reg<u32>,
    pub address_2: Reg<u32>,
    pub format: Reg<u32>,
    pub select: Reg<u32>,
    pub color_index: Reg<u32>,
    pub color_element: Reg<u32>,
    pub stride: Reg<u32>,
    /// Images for the right eye. Only the top screen uses them.
    pub right_address_1: Reg<u32>,
    pub right_address_2: Reg<u32>,
    pub brightness: Reg<u32>,
    pub backlight: Reg<u32>,
    pub fill_color: Reg<u32>,
}

impl ScreenRegisters {
    const fn new(gpu: usize, lcd: usize) -> Self {
        // SAFETY: all of these are registers of the two displays, which only read memory.
        unsafe {
            Self {
                address_1: register(gpu + 0x68),
                address_2: register(gpu + 0x6C),
                format: register(gpu + 0x70),
                select: register(gpu + 0x78),
                color_index: register(gpu + 0x80),
                color_element: register(gpu + 0x84),
                stride: register(gpu + 0x90),
                right_address_1: register(gpu + 0x94),
                right_address_2: register(gpu + 0x98),
                brightness: register(lcd + 0x40),
                backlight: register(lcd + 0x44),
                fill_color: register(lcd + 0x04),
            }
        }
    }
}

pub const TOP: ScreenRegisters = ScreenRegisters::new(0x1040_0400, 0x1020_2200);
pub const BOTTOM: ScreenRegisters = ScreenRegisters::new(0x1040_0500, 0x1020_2A00);

/// Not zero in bit 0 while the top screen shows a 3D image.
// SAFETY: a register of the LCDs.
pub const PARALLAX: Reg<u32> = unsafe { register(0x1020_2000) };

/// Line that the bottom screen shows, and the first one after the image. Unlike the top screen, it
/// has only one mode.
#[doc(alias("GPU_FB_BOTTOM_VCOUNT", "GPU_FB_BOTTOM_VBLANK"))]
// SAFETY: registers of the display.
const BOTTOM_LINE: [Reg<u32>; 2] = unsafe { [register(0x1040_0554), register(0x1040_0530)] };

/// Bit 0 of these is set while the GPU fills, copies or draws.
#[doc(alias("GPU_PSC0_CNT", "GPU_PSC1_CNT", "GPU_TRANSFER_CNT", "GPU_CMDLIST_CNT"))]
// SAFETY: registers of the GPU, which this module only reads.
const BUSY: [Reg<u32>; 4] = unsafe {
    [
        register(0x1040_001C),
        register(0x1040_002C),
        register(0x1040_0C18),
        register(0x1040_18F0),
    ]
};

impl Panel {
    pub const fn registers(self) -> ScreenRegisters {
        match self {
            Self::Top => TOP,
            Self::Bottom => BOTTOM,
        }
    }
}

/// Waits until the GPU has nothing to do. The programs must not run meanwhile.
pub(crate) fn wait_until_idle() {
    while BUSY.iter().any(|register| register.read() & 1 != 0) {}
}

/// Sets what `panel` shows for each value of red, green and blue. The GPU must not work on anything.
pub(crate) fn write_colors(panel: Panel, colors: &[u32; 256]) {
    let [line, end] = BOTTOM_LINE;
    // The display uses the colors at once, so they change between two images.
    while !(0..4).contains(&line.read().wrapping_sub(end.read())) {}

    let registers = panel.registers();
    registers.color_index.write(0);
    for &color in colors {
        registers.color_element.write(color);
    }
}
