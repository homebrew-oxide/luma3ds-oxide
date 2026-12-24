// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! From the start of the program to that of a firmware or a payload.

use core::convert::Infallible;
use core::ptr;

use luma_abi::boot::{BootType, NandType};
use luma_arm9_hw::{exceptions, soc, timer};
use luma_boot::Choice;
use luma_config::{BootOptions, Config};
use luma_firm::{DeliverArgument, FIRM_ADDRESS, Start, launch_patch};
use luma_headers::Firm;
use luma_ini::Build;
use luma_menu9::settings::Settings;
use luma_menu9::{Buttons, chainload, chainloader, config_menu, pin, splash};
use luma_screen9::{Console, Screens};
use luma_storage::{Drive, Error};

use crate::dump;
use crate::failure::Failure;
use crate::system::{EmuNand, Restart, System};

const BUILD: Build = Build {
    version: luma_abi::VERSION,
    commit_hash: match u32::from_str_radix(env!("LUMA_COMMIT_HASH"), 16) {
        Ok(hash) => hash,
        Err(_) => panic!("git gave no hash"),
    },
    is_release: matches!(env!("LUMA_IS_RELEASE").as_bytes(), b"true"),
};

fn loaded_firm() -> *const Firm {
    ptr::with_exposed_provenance(FIRM_ADDRESS as usize)
}

/// Starts what the user wants. Returns only if that is not possible.
#[doc(alias = "main")]
pub fn start(
    screens: &mut Screens<Console>,
    system: &mut System<'_>,
    restart_memory: &mut [u8; 0x1000],
) -> Result<Infallible, Failure> {
    let launch = system.launch;
    find_files(screens, system)?;
    dump::process(screens, system)?;

    let settings = Settings::load(screens, system, luma_abi::VERSION);
    let has_config = !settings.is_missing();
    let is_sd_mode = is_sd_mode(system);
    let mut boot = Boot {
        screens,
        system,
        settings,
        restart_memory,
        deliver_argument: None,
    };
    let choice = luma_boot::choose(&mut boot, launch, has_config, is_sd_mode)?;
    boot.start_firmware(choice, is_sd_mode)
}

fn is_sd_mode(system: &System<'_>) -> bool {
    system.storage.main_drive() == Some(Drive::SdCard)
}

/// Mounts the drive that `boot.firm` came from.
fn find_files(screens: &mut Screens<Console>, system: &mut System<'_>) -> Result<(), Failure> {
    let launch = system.launch;
    let mut enter = |drive| match system.storage.enter(drive) {
        Err(Error::NoMainDirectory) => Err(Failure::Message("Failed to create luma directory.")),
        result => Ok(result.is_ok()),
    };
    if launch.is_on(b"sdmc") {
        if !enter(Drive::SdCard)? {
            return Err(Failure::Message("Failed to mount SD."));
        }
    } else if launch.is_on(b"nand") {
        if !enter(Drive::CtrNand)? {
            return Err(Failure::Message("Failed to mount CTRNAND."));
        }
    } else if launch.boot_type == BootType::Ntr || launch.is_on(b"firm") {
        if !enter(Drive::SdCard)? && !enter(Drive::CtrNand)? {
            return Err(Failure::Message("Failed to mount SD and CTRNAND."));
        }
        if launch.boot_type == BootType::Ntr {
            while Buttons::pressed().intersects(Buttons::NTRBOOT) {}
            start_payload(screens, system, Buttons::empty())?;
            return Err(Failure::PowerOff);
        }
    } else {
        return Err(Failure::UnsupportedLocation(launch.mount_point()));
    }
    Ok(())
}

/// Returns if there is no payload for the buttons, or if none was chosen in the menu.
#[doc(alias = "loadHomebrewFirm")]
fn start_payload(
    screens: &mut Screens<Console>,
    system: &mut System<'_>,
    buttons: Buttons,
) -> Result<(), Failure> {
    let is_sd_mode = is_sd_mode(system);
    match chainloader::choose(screens, system, buttons, is_sd_mode)? {
        Some(launch) => start_loaded_payload(screens, &launch),
        None => Ok(()),
    }
}

fn start_loaded_payload(screens: &mut Screens<Console>, launch: &chainloader::Launch) -> ! {
    screens.prepare_for_firmlaunch();
    // SAFETY: the FIRM is the one that was checked for `launch`, the helper waits, and this never
    // returns to anything else of the program.
    unsafe { luma_menu9::start_payload(launch, loaded_firm()) }
}

struct Boot<'a, 'b> {
    screens: &'a mut Screens<Console>,
    system: &'a mut System<'b>,
    settings: Settings,
    restart_memory: &'a mut [u8; 0x1000],
    deliver_argument: Option<DeliverArgument>,
}

impl Boot<'_, '_> {
    /// What the last firmware left, the console to restart, and the options.
    fn restart(&mut self) -> (&mut DeliverArgument, Restart<'_>, &Config) {
        let mut restart = Restart {
            memory: self.restart_memory,
            screens: self.screens,
        };
        let argument = self
            .deliver_argument
            .get_or_insert_with(|| DeliverArgument::load(&mut restart));
        (argument, restart, &self.settings.config)
    }

    /// Takes the EmuNAND that is there, or the SysNAND if there is none.
    fn find_emunand(&mut self, choice: &mut Choice) -> Result<(), Failure> {
        let storage = &mut *self.system.storage;
        let Some((index, emunand)) = storage.drives().locate_emunand(choice.emunand_index) else {
            choice.nand = NandType::SysNand;
            choice.emunand_index = 0;
            return Ok(());
        };
        if !storage.drives().sdmmc().sd_is_writable() {
            return Err(Failure::Message(
                "The SD card is locked, EmuNAND can not be used.\n\
                 Please turn the write protection switch off.",
            ));
        }
        choice.emunand_index = index;
        storage.use_emunand(Some(emunand));
        Ok(())
    }

    fn start_firmware(
        mut self,
        mut choice: Choice,
        is_sd_mode: bool,
    ) -> Result<Infallible, Failure> {
        if choice.nand != NandType::SysNand {
            self.find_emunand(&mut choice)?;
        }
        let Self {
            screens,
            system,
            mut settings,
            ..
        } = self;
        let launch = system.launch;
        let is_firmlaunch = launch.boot_type == BootType::FirmLaunch;
        if !is_firmlaunch {
            settings.config.boot_options = BootOptions::new(
                choice.nand == NandType::EmuNand,
                choice.emunand_index,
                choice.no_force,
                launch.boot_type == BootType::Ntr,
            );
            settings.save_boot_options(system);
        }

        let start = Start {
            choice: &choice,
            config: &settings.config,
            is_sd_mode,
            path: &launch.path,
            commit_hash: BUILD.commit_hash,
            is_release: BUILD.is_release,
            launch_patch: launch_patch(),
        };
        let mut emunand = EmuNand(system.storage.emunand_patcher());
        // SAFETY: no payload was loaded, and nobody draws on the screens until this is dropped.
        let mut loader = unsafe { system.loader() };
        let firmware = loader.load(&start)?;
        let patched = loader.patch(&firmware, &start, &mut emunand)?;
        if let Some(address) = patched.supervisor_break {
            exceptions::set_svc_break_address(address);
        }

        system.storage.unmount();
        if !is_firmlaunch {
            screens.deinit();
        }
        screens.prepare_for_firmlaunch();
        // SAFETY: the FIRM was checked and patched, the helper waits, there are no arguments, and
        // this never returns to anything else of the program.
        unsafe { chainload(0, ptr::null(), loaded_firm()) }
    }
}

impl luma_boot::Console for Boot<'_, '_> {
    type Error = Failure;

    fn config(&self) -> &Config {
        &self.settings.config
    }

    fn buttons(&mut self) -> Buttons {
        Buttons::pressed()
    }

    fn boot_environment(&mut self) -> u32 {
        soc::boot_environment()
    }

    fn wait_milliseconds(&mut self, amount: u32) {
        timer::wait_milliseconds(amount);
    }

    fn has_twl_autoboot(&mut self) -> bool {
        self.restart().0.has_twl_autoboot()
    }

    fn set_up_homebrew_autoboot(&mut self) {
        let (argument, mut restart, config) = self.restart();
        argument.set_up_homebrew_autoboot(config, &mut restart);
    }

    fn verify_pin(&mut self, mode: u32) -> Result<bool, Failure> {
        Ok(pin::verify(self.screens, self.system, mode)?)
    }

    fn configure(&mut self, has_pin: bool, pin_mode: u32) -> Result<(), Failure> {
        let sd = is_sd_mode(self.system);
        let context = config_menu::Context {
            build: BUILD,
            boot_type: self.system.launch.boot_type,
            sd,
            emunand: sd && self.system.storage.drives().locate_emunand(0).is_some(),
            new_3ds: soc::is_new_3ds(),
        };
        let launch = config_menu::run(
            self.screens,
            self.system,
            &mut self.settings,
            &context,
            has_pin,
            pin_mode,
        )?;
        match launch {
            Some(launch) => start_loaded_payload(self.screens, &launch),
            None => Ok(()),
        }
    }

    fn show_splash(&mut self) -> bool {
        let duration = self.settings.config.splash_duration;
        splash::show(self.screens, self.system, duration)
    }

    fn start_payload(&mut self, buttons: Buttons) -> Result<(), Failure> {
        start_payload(self.screens, self.system, buttons)
    }
}
