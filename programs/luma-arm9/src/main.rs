// SPDX-License-Identifier: GPL-3.0-or-later
//! First stage: chooses, patches and starts the firmware.
#![cfg_attr(target_os = "none", no_std, no_main)]

#[cfg(target_os = "none")]
mod start;

#[cfg(target_os = "none")]
fn run(launch: Result<luma_boot::Launch, luma_boot::InvalidLoader>) -> ! {
    luma_arm9_hw::timer::start();
    luma_arm9_hw::i2c::init();
    if launch.is_ok() {
        luma_arm9_hw::exceptions::install();
    }
    luma_arm9_hw::power::off()
}

#[cfg(target_os = "none")]
#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
    loop {}
}

#[cfg(not(target_os = "none"))]
fn main() {}
