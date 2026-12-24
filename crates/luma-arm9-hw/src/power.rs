// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2020 Aurora Wright, TuxSH
//! Screens and the console itself, on and off.

use luma_mmio::Reg;

use crate::cache;
use crate::i2c::Device;

// SAFETY: a register that turns the GPU on and off. Reading it changes nothing.
const GPU_CONTROL: Reg<u32> = unsafe { Reg::new(0x1014_1200) };

/// The console has to turn off, because someone pressed the power button or closed the lid.
///
/// Libraries return this to the program, which closes its files and calls [`off`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PowerOff;

/// Whether this program or the one before it has set the screens up.
#[doc(alias = "ARESCREENSINITIALIZED")]
#[inline(always)]
pub fn are_screens_on() -> bool {
    GPU_CONTROL.read() & 0xFF != 1
}

/// Turns the power supply of the screens off.
#[inline(always)]
pub fn turn_screens_off() {
    // Nothing is left to do about an MCU that does not answer.
    let _ = Device::MCU.write_register(0x22, 1 << 0);
}

/// Turns the console off. All files must be closed.
#[doc(alias = "mcuPowerOff")]
pub fn off() -> ! {
    if are_screens_on() {
        turn_screens_off();
    }
    cache::flush_data();
    let _ = Device::MCU.write_register(0x20, 1 << 0);
    loop {
        core::hint::spin_loop();
    }
}
