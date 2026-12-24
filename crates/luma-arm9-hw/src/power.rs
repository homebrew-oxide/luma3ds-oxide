// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2020 Aurora Wright, TuxSH
//! Turning the console off.

use crate::cache;
use crate::i2c::Device;

/// The console has to turn off, because someone pressed the power button or closed the lid.
///
/// Libraries return this to the program, which closes its files and calls [`off`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PowerOff;

/// Turns the console off. With `screens`, their power supply goes off first.
///
/// All files must be closed.
#[doc(alias = "mcuPowerOff")]
pub fn off(screens: bool) -> ! {
    // Nothing is left to do about an MCU that does not answer.
    if screens {
        let _ = Device::MCU.write_register(0x22, 1 << 0);
    }
    cache::flush_data();
    let _ = Device::MCU.write_register(0x20, 1 << 0);
    loop {
        core::hint::spin_loop();
    }
}
