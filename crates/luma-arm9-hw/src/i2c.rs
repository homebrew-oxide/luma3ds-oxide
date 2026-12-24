// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2017 derrek, profi200
// Copyright (C) 2016-2020 Aurora Wright, TuxSH
//! Chips on the three I2C buses.
//!
//! The functions stay in the ITCM, because the exception handlers use them.

use luma_mmio::{Reg, Width};

const STOP: u8 = 1 << 0;
const START: u8 = 1 << 1;
const ERROR: u8 = 1 << 2;
const ACK: u8 = 1 << 4;
const READ: u8 = 1 << 5;
const IRQ_ENABLE: u8 = 1 << 6;
const ENABLE: u8 = 1 << 7;

/// The chip did not answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NoAnswer;

type Result<T = ()> = core::result::Result<T, NoAnswer>;

/// The address of the registers of a bus.
///
/// Only the address, because the compiler puts a larger constant outside the ITCM.
#[derive(Clone, Copy)]
struct Bus(usize);

impl Bus {
    const ALL: [Self; 3] = [Self(0x1016_1000), Self(0x1014_4000), Self(0x1014_8000)];

    #[inline(always)]
    fn register<T: Width>(self, offset: usize) -> Reg<T> {
        // SAFETY: `ALL` has the only addresses. The buses do not access memory.
        unsafe { Reg::new(self.0 + offset) }
    }

    #[inline(always)]
    fn data(self) -> Reg<u8> {
        self.register(0)
    }

    #[inline(always)]
    fn control(self) -> Reg<u8> {
        self.register(1)
    }

    #[inline(always)]
    fn wait(self) {
        while self.control().read() & ENABLE != 0 {}
    }

    #[inline(always)]
    fn send(self, value: u8, flags: u8) -> Result {
        self.data().write(value);
        self.control().write(ENABLE | IRQ_ENABLE | flags);
        self.wait();
        if self.control().read() & ACK == 0 {
            self.control().write(ENABLE | IRQ_ENABLE | ERROR | STOP);
            return Err(NoAnswer);
        }
        Ok(())
    }

    #[inline(always)]
    fn receive(self, flags: u8) -> u8 {
        self.control().write(ENABLE | IRQ_ENABLE | READ | flags);
        self.wait();
        self.data().read()
    }
}

/// Sets all buses to the clock that the chips expect.
#[doc(alias = "I2C_init")]
pub fn init() {
    for bus in Bus::ALL {
        bus.wait();
        bus.register::<u16>(2).write(2);
        bus.register::<u16>(4).write(1280);
    }
}

/// A chip on one of the buses.
#[doc(alias = "I2cDevice")]
#[derive(Clone, Copy)]
pub struct Device {
    bus: Bus,
    address: u8,
}

impl Device {
    /// The controller of power, LEDs, volume and battery.
    #[doc(alias = "I2C_DEV_MCU")]
    pub const MCU: Self = Self::new(1, 0x4A);
    #[doc(alias = "I2C_DEV_LCD_TOP")]
    pub const LCD_TOP: Self = Self::new(1, 0x2C);
    #[doc(alias = "I2C_DEV_LCD_BOT")]
    pub const LCD_BOTTOM: Self = Self::new(1, 0x2E);
    /// Memory with the calibration data. Only consoles for developers have it.
    #[doc(alias = "I2C_DEV_EEPROM")]
    pub const EEPROM: Self = Self::new(2, 0xA0);

    const fn new(bus: usize, address: u8) -> Self {
        Self {
            bus: Bus::ALL[bus],
            address,
        }
    }

    #[inline(always)]
    fn select(self, register: u8, read: bool) -> Result {
        let mut result = Err(NoAnswer);
        for _ in 0..8 {
            self.bus.wait();
            result = self
                .bus
                .send(self.address, START)
                .and_then(|()| self.bus.send(register, 0))
                .and_then(|()| match read {
                    true => self.bus.send(self.address | 1, START),
                    false => Ok(()),
                });
            if result.is_ok() {
                break;
            }
        }
        result
    }

    /// Reads the registers from `register` on.
    #[doc(alias = "I2C_readRegBuf")]
    #[cfg_attr(target_os = "none", unsafe(link_section = ".itcm.text"))]
    pub fn read(self, register: u8, output: &mut [u8]) -> Result {
        let Some((last, others)) = output.split_last_mut() else {
            return Ok(());
        };
        self.select(register, true)?;
        for byte in others {
            *byte = self.bus.receive(ACK);
        }
        *last = self.bus.receive(STOP);
        Ok(())
    }

    /// Writes the registers from `register` on.
    #[doc(alias = "I2C_writeRegBuf")]
    #[cfg_attr(target_os = "none", unsafe(link_section = ".itcm.text"))]
    pub fn write(self, register: u8, input: &[u8]) -> Result {
        let Some((&last, others)) = input.split_last() else {
            return Ok(());
        };
        self.select(register, false)?;
        for &byte in others {
            self.bus.send(byte, 0)?;
        }
        self.bus.send(last, STOP)
    }

    /// Reads one register.
    #[doc(alias = "I2C_readReg")]
    #[inline(always)]
    pub fn read_register(self, register: u8) -> Result<u8> {
        let mut value = [0];
        self.read(register, &mut value)?;
        Ok(value[0])
    }

    /// Writes one register.
    #[doc(alias = "I2C_writeReg")]
    #[inline(always)]
    pub fn write_register(self, register: u8, value: u8) -> Result {
        self.write(register, &[value])
    }
}
