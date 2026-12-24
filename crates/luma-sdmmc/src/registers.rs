// SPDX-License-Identifier: MPL-2.0 OR GPL-2.0-or-later
// Copyright (c) 2014-2015, Normmatt

use luma_mmio::Reg;

/// The 16-bit registers of the controller that the driver uses, with their offsets.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u16)]
pub enum Register {
    #[doc(alias = "REG_SDCMD")]
    Command = 0x00,
    #[doc(alias = "REG_SDPORTSEL")]
    Port = 0x02,
    #[doc(alias = "REG_SDCMDARG0")]
    ArgumentLow = 0x04,
    #[doc(alias = "REG_SDCMDARG1")]
    ArgumentHigh = 0x06,
    #[doc(alias = "REG_SDSTOP")]
    Stop = 0x08,
    #[doc(alias = "REG_SDBLKCOUNT")]
    BlockCount = 0x0A,
    #[doc(alias = "REG_SDRESP0")]
    Response0 = 0x0C,
    Response1 = 0x0E,
    Response2 = 0x10,
    Response3 = 0x12,
    Response4 = 0x14,
    Response5 = 0x16,
    Response6 = 0x18,
    Response7 = 0x1A,
    #[doc(alias = "REG_SDSTATUS0")]
    Status0 = 0x1C,
    #[doc(alias = "REG_SDSTATUS1")]
    Status1 = 0x1E,
    #[doc(alias = "REG_SDIRMASK0")]
    InterruptMask0 = 0x20,
    #[doc(alias = "REG_SDIRMASK1")]
    InterruptMask1 = 0x22,
    #[doc(alias = "REG_SDCLKCTL")]
    Clock = 0x24,
    #[doc(alias = "REG_SDBLKLEN")]
    BlockLength = 0x26,
    #[doc(alias = "REG_SDOPT")]
    Options = 0x28,
    #[doc(alias = "REG_DATACTL")]
    DataControl = 0xD8,
    #[doc(alias = "REG_SDRESET")]
    Reset = 0xE0,
    #[doc(alias = "SDCTL_RESERVED7")]
    Reserved7 = 0xFC,
    #[doc(alias = "SDCTL_RESERVED8")]
    Reserved8 = 0xFE,
    #[doc(alias = "REG_DATACTL32")]
    DataControl32 = 0x100,
    #[doc(alias = "REG_SDBLKLEN32")]
    BlockLength32 = 0x104,
    #[doc(alias = "REG_SDBLKCOUNT32")]
    BlockCount32 = 0x108,
}

/// Access to the controller, so that tests can put a model in its place.
pub trait Registers {
    fn read(&mut self, register: Register) -> u16;

    fn write(&mut self, register: Register, value: u16);

    /// Takes the next word that came from the device.
    fn read_fifo(&mut self) -> u32;

    /// Hands over the next word for the device.
    fn write_fifo(&mut self, value: u32);

    /// Writes the register that gives power to the devices and joins them to the controller.
    fn write_power(&mut self, value: u32);

    /// Runs an empty loop `count` times.
    #[doc(alias = "waitcycles")]
    fn wait(&mut self, count: u32);
}

/// The controller of the console.
#[derive(Clone, Copy, Debug)]
pub struct Hardware;

const BASE: usize = 0x1000_6000;
// SAFETY: a register of the ARM9 that only the drives depend on.
const POWER: Reg<u32> = unsafe { Reg::new(0x1000_0020) };
// SAFETY: the data port of the controller, which does not access memory.
const FIFO: Reg<u32> = unsafe { Reg::new(BASE + 0x10C) };

impl Hardware {
    #[inline(always)]
    fn register(register: Register) -> Reg<u16> {
        // SAFETY: every `Register` is one of the controller, which does not access memory.
        unsafe { Reg::new(BASE + register as usize) }
    }
}

impl Registers for Hardware {
    #[inline(always)]
    fn read(&mut self, register: Register) -> u16 {
        Self::register(register).read()
    }

    #[inline(always)]
    fn write(&mut self, register: Register, value: u16) {
        Self::register(register).write(value);
    }

    #[inline(always)]
    fn read_fifo(&mut self) -> u32 {
        FIFO.read()
    }

    #[inline(always)]
    fn write_fifo(&mut self, value: u32) {
        FIFO.write(value);
    }

    #[inline(always)]
    fn write_power(&mut self, value: u32) {
        POWER.write(value);
    }

    fn wait(&mut self, count: u32) {
        // The devices get the time that these instructions take, so they are the original ones.
        #[cfg(target_arch = "arm")]
        {
            let mut left = count;
            // SAFETY: the loop accesses `left` only.
            unsafe {
                core::arch::asm!(
                    "2:",
                    "ldr {value}, [{left}]",
                    "subs {next}, {value}, #1",
                    "str {next}, [{left}]",
                    "cmp {value}, #0",
                    "bne 2b",
                    left = in(reg) &raw mut left,
                    value = out(reg) _,
                    next = out(reg) _,
                    options(nostack),
                );
            }
        }
        #[cfg(not(target_arch = "arm"))]
        for _ in 0..count {
            core::hint::spin_loop();
        }
    }
}
