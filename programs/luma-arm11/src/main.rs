// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2020 Aurora Wright, TuxSH
//! Runs the screens for the first stage.
#![cfg_attr(target_os = "none", no_std, no_main)]

#[cfg(any(target_os = "none", test))]
// The tests reach only a part of the registers.
#[cfg_attr(test, allow(dead_code))]
mod lcd;
#[cfg(target_os = "none")]
mod start;

#[cfg(target_os = "none")]
#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
    loop {}
}

#[cfg(not(target_os = "none"))]
fn main() {}

#[cfg(test)]
mod tests {
    use super::lcd::{self, Bus};

    struct Registers {
        writes: Vec<(u32, u32)>,
        value: u32,
    }

    impl Bus for Registers {
        fn read(&mut self, _: u32) -> u32 {
            self.value
        }

        fn write(&mut self, address: u32, value: u32) {
            self.writes.push((address, value));
        }
    }

    #[test]
    fn swapping_keeps_the_other_bits() {
        let mut bus = Registers {
            writes: Vec::new(),
            value: 0x10101,
        };
        lcd::swap(&mut bus, false);
        assert_eq!(bus.writes, [(0x1040_0478, 0x10100), (0x1040_0578, 0x10100)]);
    }

    #[test]
    fn clears_both_images() {
        let mut bus = Registers {
            writes: Vec::new(),
            value: 2,
        };
        lcd::clear(&mut bus, &luma_abi::arm11::FRAMEBUFFERS[0]);
        assert_eq!(
            bus.writes[..2],
            [(0x1040_0010, 0x0306_0000), (0x1040_0014, 0x0306_8CA0)]
        );
        assert_eq!(
            bus.writes[4..6],
            [(0x1040_0020, 0x0306_8CA0), (0x1040_0024, 0x0306_FD20)]
        );
    }
}
