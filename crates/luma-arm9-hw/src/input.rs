// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2020 Aurora Wright, TuxSH
//! Buttons.

use bitflags::bitflags;
use luma_mmio::Reg;

use crate::i2c::Device;
use crate::power::PowerOff;
use crate::timer;

// SAFETY: a register that reads the buttons.
const PAD: Reg<u32> = unsafe { Reg::new(0x1014_6000) };

bitflags! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
    pub struct Buttons: u32 {
        const A = 1 << 0;
        const B = 1 << 1;
        const SELECT = 1 << 2;
        const START = 1 << 3;
        const RIGHT = 1 << 4;
        const LEFT = 1 << 5;
        const UP = 1 << 6;
        const DOWN = 1 << 7;
        const R = 1 << 8;
        const L = 1 << 9;
        const X = 1 << 10;
        const Y = 1 << 11;

        #[doc(alias = "DPAD_BUTTONS")]
        const DPAD = Self::RIGHT.bits() | Self::LEFT.bits() | Self::UP.bits() | Self::DOWN.bits();
        /// Start the safe mode firmware of the console.
        const SAFE_MODE = Self::R.bits() | Self::L.bits() | Self::A.bits() | Self::UP.bits();
        /// Each starts a payload.
        #[doc(alias = "SINGLE_PAYLOAD_BUTTONS")]
        const PAYLOAD = Self::B.bits() | Self::X.bits() | Self::Y.bits();
        /// Each starts a payload together with [`Self::L`].
        #[doc(alias = "L_PAYLOAD_BUTTONS")]
        const PAYLOAD_WITH_L =
            Self::R.bits() | Self::A.bits() | Self::START.bits() | Self::SELECT.bits();
        #[doc(alias = "MENU_BUTTONS")]
        const MENU = Self::DPAD.bits() | Self::A.bits() | Self::START.bits();
        /// Everything that can be part of a PIN.
        #[doc(alias = "PIN_BUTTONS")]
        const PIN = Self::DPAD.bits()
            | Self::A.bits()
            | Self::B.bits()
            | Self::X.bits()
            | Self::Y.bits()
            | Self::START.bits()
            | Self::SELECT.bits();
        /// Held to start from a DS cartridge.
        #[doc(alias = "NTRBOOT_BUTTONS")]
        const NTRBOOT = Self::START.bits() | Self::SELECT.bits() | Self::X.bits();
    }
}

impl Buttons {
    /// The buttons that are down now.
    #[doc(alias = "HID_PAD")]
    #[inline(always)]
    pub fn pressed() -> Self {
        Self::from_bits_retain(PAD.read() ^ 0xFFF)
    }
}

/// Waits for buttons and for the reasons to turn off.
#[derive(Debug)]
pub struct Input {
    lid_turns_off: bool,
    delay: u64,
}

impl Input {
    /// `lid_turns_off` must be `false` after a start from a DS cartridge, which works with a closed
    /// lid only.
    pub const fn new(lid_turns_off: bool) -> Self {
        Self {
            lid_turns_off,
            delay: 0,
        }
    }

    /// Waits until the buttons change to a new combination.
    #[doc(alias = "waitInput")]
    pub fn wait(&mut self) -> Result<Buttons, PowerOff> {
        self.wait_for(None)
    }

    /// Like [`Self::wait`], but the directional pad repeats while it is down.
    #[doc(alias = "waitInput")]
    pub fn wait_in_menu(&mut self) -> Result<Buttons, PowerOff> {
        self.delay = if self.delay > 0 { 87 } else { 143 };
        self.wait_for(Some(timer::milliseconds()))
    }

    fn wait_for(&mut self, repeats_since: Option<u64>) -> Result<Buttons, PowerOff> {
        let mut old = Buttons::pressed();
        loop {
            let buttons = Buttons::pressed();
            if buttons.is_empty() {
                self.check_power()?;
                old = Buttons::empty();
                self.delay = 0;
                continue;
            }
            let repeats = repeats_since.is_some_and(|start| {
                buttons.intersects(Buttons::DPAD) && timer::milliseconds() - start >= self.delay
            });
            if buttons == old && !repeats {
                continue;
            }
            // The contacts bounce.
            if (0..0x13000).all(|_| buttons == Buttons::pressed()) {
                return Ok(buttons);
            }
        }
    }

    fn check_power(&self) -> Result<(), PowerOff> {
        // An MCU that does not answer reads as 0xFF: lid open, power button pressed.
        let read = |register| {
            let value = Device::MCU.read_register(register).unwrap_or(0xFF);
            timer::wait_milliseconds(5);
            value
        };
        if self.lid_turns_off && read(0xF) & 2 == 0 {
            return Err(PowerOff);
        }
        if read(0x10) & 1 != 0 {
            return Err(PowerOff);
        }
        Ok(())
    }
}
