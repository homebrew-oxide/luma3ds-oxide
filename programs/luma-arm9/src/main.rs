// SPDX-License-Identifier: GPL-3.0-or-later
//! First stage: chooses, patches and starts the firmware.
#![cfg_attr(target_os = "none", no_std, no_main)]

#[cfg(target_os = "none")]
mod boot;
#[cfg(target_os = "none")]
mod dump;
#[cfg(target_os = "none")]
mod failure;
#[cfg(target_os = "none")]
mod start;
#[cfg(target_os = "none")]
mod system;

#[cfg(target_os = "none")]
use {
    core::convert::Infallible,
    failure::Failure,
    luma_abi::boot::BootType,
    luma_arm9_hw::i2c::{self, Device},
    luma_arm9_hw::{exceptions, input::Input, power, timer},
    luma_boot::{InvalidLoader, Launch},
    luma_crypto::MissingKey,
    luma_screen9::{Console, Formatted, Screens},
    luma_storage::{Buffers, Storage},
    system::System,
};

/// Memory of the last firmware with its arguments for the next one.
#[cfg(target_os = "none")]
const RESTART_MEMORY: usize = 0x2000_0000;

/// `keys` tells whether the key slots are as firmware expects them.
#[cfg(target_os = "none")]
fn run(launch: Result<Launch, InvalidLoader>, keys: Result<(), MissingKey>) -> ! {
    static mut BUFFERS: Buffers = Buffers::new();

    timer::start();
    i2c::init();
    let boot_type = launch.map_or(BootType::Boot9strap, |launch| launch.boot_type);
    // SAFETY: this runs once, the helper on the ARM11 is up, and what loads files to the video
    // memory does so while nobody draws.
    let console = unsafe { Console::new() };
    let mut screens = Screens::new(console, boot_type == BootType::FirmLaunch);
    let mut input = Input::new(!matches!(
        boot_type,
        BootType::Boot9strapNtr | BootType::Ntr
    ));
    let buffers = &raw mut BUFFERS;
    // SAFETY: this runs once.
    let mut storage = Storage::new(unsafe { &mut *buffers });

    let Err(failure) = start(launch, keys, &mut screens, &mut input, &mut storage);
    if !matches!(failure, Failure::PowerOff) {
        screens.show_error(Formatted::new(format_args!("{failure}")).as_bytes());
        // The console turns off for each button, also for the power button.
        let _ = input.wait();
    }
    storage.unmount();
    if screens.is_ready() {
        screens.clear(false);
    }
    power::off()
}

#[cfg(target_os = "none")]
fn start(
    launch: Result<Launch, InvalidLoader>,
    keys: Result<(), MissingKey>,
    screens: &mut Screens<Console>,
    input: &mut Input,
    storage: &mut Storage,
) -> Result<Infallible, Failure> {
    // An MCU that does not answer reads as 0xFF.
    let version = [0, 1].map(|register| Device::MCU.read_register(register).unwrap_or(0xFF));
    let (major, minor) = (version[0].wrapping_sub(0x10), version[1]);
    if major < 1 {
        return Err(Failure::OldMcu { major, minor });
    }
    const CONSOLE_INFO: u8 = 0x7F;
    let mut info = [0; 9];
    // Without an answer, the backup has no calibration data of a developer unit.
    let _ = Device::MCU.read(CONSOLE_INFO, &mut info);

    let launch = launch?;
    exceptions::install();
    keys?;
    let mut system = System {
        storage,
        input,
        launch: &launch,
        console_type: info[0],
    };
    // SAFETY: this runs once, and nothing else uses this part of the memory.
    let restart_memory = unsafe { &mut *core::ptr::with_exposed_provenance_mut(RESTART_MEMORY) };
    boot::start(screens, &mut system, restart_memory)
}

#[cfg(target_os = "none")]
#[panic_handler]
fn panic(info: &core::panic::PanicInfo<'_>) -> ! {
    // SAFETY: the rest of the program never runs again, so its value is not in use.
    let mut screens = Screens::new(unsafe { Console::new() }, false);
    screens.show_error(Formatted::new(format_args!("{info}")).as_bytes());
    let _ = Input::new(false).wait();
    power::off()
}

#[cfg(not(target_os = "none"))]
fn main() {}
