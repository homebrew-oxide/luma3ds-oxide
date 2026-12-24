// SPDX-License-Identifier: GPL-3.0-or-later
//! First stage: chooses, patches and starts the firmware.
#![cfg_attr(target_os = "none", no_std, no_main)]

#[cfg(target_os = "none")]
mod failure;
#[cfg(target_os = "none")]
mod start;

#[cfg(target_os = "none")]
use {
    failure::Failure,
    luma_abi::boot::BootType,
    luma_arm9_hw::{exceptions, i2c, input::Input, power, timer},
    luma_boot::{InvalidLoader, Launch},
    luma_screen9::{Console, Formatted, Screens},
};

#[cfg(target_os = "none")]
fn run(launch: Result<Launch, InvalidLoader>) -> ! {
    timer::start();
    i2c::init();
    let boot_type = launch.map_or(BootType::Boot9strap, |launch| launch.boot_type);
    // SAFETY: this runs once, the helper on the ARM11 is up, and the images have their memory to
    // themselves.
    let console = unsafe { Console::new() };
    let mut screens = Screens::new(console, boot_type == BootType::FirmLaunch);
    let mut input = Input::new(!matches!(
        boot_type,
        BootType::Boot9strapNtr | BootType::Ntr
    ));

    match boot(launch) {
        Ok(()) | Err(Failure::PowerOff) => {}
        Err(failure) => {
            screens.show_error(Formatted::new(format_args!("{failure}")).as_bytes());
            // The console turns off for each button, also for the power button.
            let _ = input.wait();
        }
    }
    if screens.is_ready() {
        screens.clear(false);
    }
    power::off()
}

#[cfg(target_os = "none")]
fn boot(launch: Result<Launch, InvalidLoader>) -> Result<(), Failure> {
    // An MCU that does not answer reads as 0xFF.
    let version = [0, 1].map(|register| i2c::Device::MCU.read_register(register).unwrap_or(0xFF));
    let (major, minor) = (version[0].wrapping_sub(0x10), version[1]);
    if major < 1 {
        return Err(Failure::OldMcu { major, minor });
    }
    launch?;
    exceptions::install();
    Ok(())
}

#[cfg(target_os = "none")]
#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
    loop {}
}

#[cfg(not(target_os = "none"))]
fn main() {}
