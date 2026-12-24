// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2020 Aurora Wright, TuxSH
//! The registers of the screens, after code by dark_samus, bil1s, Normmatt, delebile and tiniVi.
//!
//! Each function reads and writes them in the order of Luma3DS.

use luma_abi::arm11::{Framebuffers, InitScreens, SCREEN_BOTTOM_SIZE, SCREEN_TOP_SIZE};

/// Access to registers by their physical address.
pub trait Bus {
    fn read(&mut self, address: u32) -> u32;
    fn write(&mut self, address: u32, value: u32);
}

/// Power and clocks of the graphics hardware.
const PDN_GPU: u32 = 0x1014_1200;
/// Color that covers a screen instead of its image.
const FILL: [u32; 2] = [0x1020_2204, 0x1020_2A04];
const BACKLIGHT: [u32; 2] = [0x1020_2240, 0x1020_2A40];
const BACKLIGHT_PWM: [u32; 2] = [0x1020_2244, 0x1020_2A44];
/// Registers of the two display controllers.
const PDC: [u32; 2] = [0x1040_0400, 0x1040_0500];
/// Offsets of the registers of a display controller.
const ADDRESS_LEFT: u32 = 0x68;
const ADDRESS_LEFT_2: u32 = 0x6C;
const FORMAT: u32 = 0x70;
const SELECT: u32 = 0x78;
const LUT_INDEX: u32 = 0x80;
const LUT_DATA: u32 = 0x84;
const STRIDE: u32 = 0x90;
const ADDRESS_RIGHT: u32 = 0x94;
const ADDRESS_RIGHT_2: u32 = 0x98;

/// Timing of a controller, as offsets and values.
type Timing = [(u32, u32); 22];

#[rustfmt::skip]
const TOP_TIMING: Timing = [
    (0x00, 0x1C2), (0x04, 0xD1), (0x08, 0x1C1), (0x0C, 0x1C1), (0x10, 0), (0x14, 0xCF),
    (0x18, 0xD1), (0x1C, 0x01C5_01C1), (0x20, 0x1_0000), (0x24, 0x19D), (0x28, 0x2),
    (0x2C, 0x192), (0x30, 0x192), (0x34, 0x192), (0x38, 0x1), (0x3C, 0x2),
    (0x40, 0x0196_0192), (0x44, 0), (0x48, 0), (0x5C, 0x00F0_0190), (0x60, 0x01C1_00D1),
    (0x64, 0x0192_0002),
];

#[rustfmt::skip]
const BOTTOM_TIMING: Timing = [
    (0x00, 0x1C2), (0x04, 0xD1), (0x08, 0x1C1), (0x0C, 0x1C1), (0x10, 0xCD), (0x14, 0xCF),
    (0x18, 0xD1), (0x1C, 0x01C5_01C1), (0x20, 0x1_0000), (0x24, 0x19D), (0x28, 0x52),
    (0x2C, 0x192), (0x30, 0x192), (0x34, 0x4F), (0x38, 0x50), (0x3C, 0x52),
    (0x40, 0x0198_0194), (0x44, 0), (0x48, 0x11), (0x5C, 0x00F0_0140), (0x60, 0x01C1_00D1),
    (0x64, 0x0192_0052),
];

/// Pixel format of the top screen, with its interlacing, and of the bottom one.
const FORMATS: [u32; 2] = [0x8_0341, 0x8_0301];
/// Bytes of a column of pixels.
const COLUMN: u32 = 0x2D0;

fn both(bus: &mut impl Bus, registers: [u32; 2], value: u32) {
    for register in registers {
        bus.write(register, value);
    }
}

/// An identity table for the color correction.
fn write_lut(bus: &mut impl Bus, controller: u32) {
    bus.write(controller + LUT_INDEX, 0);
    for level in 0..256 {
        bus.write(controller + LUT_DATA, 0x10101 * level);
    }
}

#[doc(alias = "initScreens")]
pub fn init(bus: &mut impl Bus, arguments: &InitScreens) {
    let [front, back] = arguments.framebuffers;
    let [top, bottom] = PDC;

    bus.write(PDN_GPU, 0x1007F);
    // Black, so that what is in the memory does not flash up.
    both(bus, FILL, 0x0100_0000);

    bus.write(0x1020_2014, 1);
    let clocks = bus.read(0x1020_200C);
    bus.write(0x1020_200C, clocks & 0xFFFE_FFFE);
    both(bus, BACKLIGHT, arguments.brightness);
    both(bus, BACKLIGHT_PWM, 0x1023E);

    for (offset, value) in TOP_TIMING {
        bus.write(top + offset, value);
    }
    bus.write(top + ADDRESS_LEFT, front.top_left);
    bus.write(top + ADDRESS_LEFT_2, back.top_left);
    bus.write(top + FORMAT, FORMATS[0]);
    bus.write(top + 0x74, 0x0001_0501);
    bus.write(top + SELECT, 0);
    bus.write(top + ADDRESS_RIGHT, front.top_right);
    bus.write(top + ADDRESS_RIGHT_2, back.top_right);
    bus.write(top + STRIDE, COLUMN);
    bus.write(top + 0x9C, 0);
    write_lut(bus, top);

    for (offset, value) in BOTTOM_TIMING {
        bus.write(bottom + offset, value);
    }
    bus.write(bottom + ADDRESS_LEFT, front.bottom);
    bus.write(bottom + ADDRESS_LEFT_2, back.bottom);
    bus.write(bottom + FORMAT, FORMATS[1]);
    bus.write(bottom + 0x74, 0x0001_0501);
    bus.write(bottom + SELECT, 0);
    bus.write(bottom + STRIDE, COLUMN);
    bus.write(bottom + 0x9C, 0);
    write_lut(bus, bottom);

    both(bus, FILL, 0);
}

#[doc(alias = "setupFramebuffers")]
pub fn set_framebuffers(bus: &mut impl Bus, [front, back]: &[Framebuffers; 2]) {
    let [top, bottom] = PDC;
    both(bus, FILL, 0x0100_0000);

    bus.write(top + ADDRESS_LEFT, front.top_left);
    bus.write(top + ADDRESS_LEFT_2, back.top_left);
    bus.write(top + ADDRESS_RIGHT, front.top_right);
    bus.write(top + ADDRESS_RIGHT_2, back.top_right);
    bus.write(bottom + ADDRESS_LEFT, front.bottom);
    bus.write(bottom + ADDRESS_LEFT_2, back.bottom);

    for (controller, format) in PDC.into_iter().zip(FORMATS) {
        bus.write(controller + FORMAT, format);
        bus.write(controller + SELECT, 0);
        bus.write(controller + STRIDE, COLUMN);
    }

    both(bus, FILL, 0);
}

/// Fills both images of a frame with black, with the two fill units of the GPU at once.
#[doc(alias = "clearScreens")]
pub fn clear(bus: &mut impl Bus, frame: &Framebuffers) {
    const UNITS: [u32; 2] = [0x1040_0010, 0x1040_0020];
    let images = [
        (frame.top_left, SCREEN_TOP_SIZE),
        (frame.bottom, SCREEN_BOTTOM_SIZE),
    ];
    for (unit, (start, size)) in UNITS.into_iter().zip(images) {
        bus.write(unit, start >> 3);
        bus.write(unit + 4, start.wrapping_add(size) >> 3);
        bus.write(unit + 8, 0);
        // 32-bit pattern, start.
        bus.write(unit + 12, 2 << 8 | 1);
    }
    while !(bus.read(UNITS[0] + 12) & 2 != 0 && bus.read(UNITS[1] + 12) & 2 != 0) {}
}

#[doc(alias = "swapFramebuffers")]
pub fn swap(bus: &mut impl Bus, alternate: bool) {
    for controller in PDC {
        let value = bus.read(controller + SELECT);
        bus.write(controller + SELECT, value & !1 | u32::from(alternate));
    }
}

#[doc(alias = "updateBrightness")]
pub fn set_brightness(bus: &mut impl Bus, level: u32) {
    both(bus, BACKLIGHT, level);
}

#[doc(alias = "deinitScreens")]
pub fn deinit(bus: &mut impl Bus) {
    bus.write(BACKLIGHT_PWM[1], 0);
    bus.write(BACKLIGHT_PWM[0], 0);
    bus.write(0x1020_2014, 0);
}

/// Turns off what the New 3DS does to the backlight. The registers ignore writes on other consoles.
#[doc(alias = "zerofillN3dsAblRegisters")]
pub fn zero_fill_backlight(bus: &mut impl Bus) {
    for register in [0x1020_2250, 0x1020_2254, 0x1020_2A50, 0x1020_2A54] {
        bus.write(register, 0);
    }
    for index in 0..64 {
        both(bus, [0x1020_2300 + 4 * index, 0x1020_2B00 + 4 * index], 0);
    }
}
