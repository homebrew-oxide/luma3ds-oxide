// SPDX-License-Identifier: GPL-3.0-or-later

use luma_mmio::{Reg, Width};

/// A block of registers. Offsets are in bytes from its start.
pub trait Registers {
    fn read_u8(&mut self, offset: usize) -> u8;
    fn read_u32(&mut self, offset: usize) -> u32;
    fn write_u8(&mut self, offset: usize, value: u8);
    fn write_u16(&mut self, offset: usize, value: u16);
    fn write_u32(&mut self, offset: usize, value: u32);
}

impl<R: Registers> Registers for &mut R {
    fn read_u8(&mut self, offset: usize) -> u8 {
        R::read_u8(self, offset)
    }
    fn read_u32(&mut self, offset: usize) -> u32 {
        R::read_u32(self, offset)
    }
    fn write_u8(&mut self, offset: usize, value: u8) {
        R::write_u8(self, offset, value);
    }
    fn write_u16(&mut self, offset: usize, value: u16) {
        R::write_u16(self, offset, value);
    }
    fn write_u32(&mut self, offset: usize, value: u32) {
        R::write_u32(self, offset, value);
    }
}

macro_rules! hardware {
    ($(#[$attribute:meta])* $name:ident, $base:literal, $size:literal) => {
        $(#[$attribute])*
        #[derive(Clone, Copy, Debug)]
        pub struct $name;

        impl $name {
            #[inline(always)]
            fn at<T: Width>(offset: usize) -> Reg<T> {
                assert!(offset < $size && offset % size_of::<T>() == 0);
                // SAFETY: inside of the registers of the engine, which cannot access memory.
                #[allow(unsafe_code)]
                unsafe {
                    Reg::new($base + offset)
                }
            }
        }

        impl Registers for $name {
            #[inline(always)]
            fn read_u8(&mut self, offset: usize) -> u8 {
                Self::at(offset).read()
            }
            #[inline(always)]
            fn read_u32(&mut self, offset: usize) -> u32 {
                Self::at(offset).read()
            }
            #[inline(always)]
            fn write_u8(&mut self, offset: usize, value: u8) {
                Self::at(offset).write(value);
            }
            #[inline(always)]
            fn write_u16(&mut self, offset: usize, value: u16) {
                Self::at(offset).write(value);
            }
            #[inline(always)]
            fn write_u32(&mut self, offset: usize, value: u32) {
                Self::at(offset).write(value);
            }
        }
    };
}

hardware! {
    /// The AES engine of the console.
    AesRegisters, 0x1000_9000, 0x200
}
hardware! {
    /// The SHA engine of the console.
    ShaRegisters, 0x1000_A000, 0x100
}
