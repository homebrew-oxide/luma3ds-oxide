// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! Which firmware starts, from the buttons, the options and the last start.

use luma_abi::boot::{BootType, FirmwareType, NandType};
use luma_arm9_hw::input::Buttons;
use luma_arm9_hw::power::PowerOff;
use luma_config::{Config, MultiOption, Options};

use crate::Launch;

/// What the choice depends on and what happens on the way.
pub trait Console {
    type Error: From<PowerOff>;

    fn config(&self) -> &Config;
    /// The buttons that are down now.
    fn buttons(&mut self) -> Buttons;
    /// See [`luma_arm9_hw::soc::boot_environment`].
    fn boot_environment(&mut self) -> u32;
    fn wait_milliseconds(&mut self, amount: u32);
    /// Whether a DSi title asked for another title with the next start.
    #[doc(alias = "hasValidTlncAutobootParams")]
    fn has_twl_autoboot(&mut self) -> bool;
    /// Has the HOME Menu start the title for homebrew.
    #[doc(alias = "configureHomebrewAutoboot")]
    fn set_up_homebrew_autoboot(&mut self);
    /// Asks for the PIN if there is one, and returns whether there is.
    #[doc(alias = "verifyPin")]
    fn verify_pin(&mut self, mode: u32) -> Result<bool, Self::Error>;
    #[doc(alias = "configMenu")]
    fn configure(&mut self, has_pin: bool, pin_mode: u32) -> Result<(), Self::Error>;
    /// Returns whether there is a splash screen.
    #[doc(alias = "loadSplash")]
    fn show_splash(&mut self) -> bool;
    /// Starts the payload for `buttons`, or the menu with all of them if there are none. Returns if
    /// there is no such payload.
    #[doc(alias = "loadHomebrewFirm")]
    fn start_payload(&mut self, buttons: Buttons) -> Result<(), Self::Error>;
}

/// The firmware to start.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Choice {
    pub firmware: FirmwareType,
    pub nand: NandType,
    pub emunand_index: u32,
    #[doc(alias = "isSafeMode")]
    pub safe_mode: bool,
    /// The system modules have to start the SD card.
    #[doc(alias = "needToInitSd")]
    pub initialize_sd: bool,
    /// Keep the firmware from writing to the partitions that Luma3DS starts from.
    #[doc(alias = "isFirmProtEnabled")]
    pub protect_firm: bool,
    /// See [`luma_config::BootOptions::no_force`].
    #[doc(alias = "isNoForceFlagSet")]
    pub no_force: bool,
}

const SAFE_MODE: Choice = Choice {
    firmware: FirmwareType::Native,
    nand: NandType::SysNand,
    emunand_index: 0,
    safe_mode: true,
    initialize_sd: true,
    protect_firm: true,
    no_force: false,
};

/// Decides what to start.
///
/// `has_config` is `false` if there is no `config.ini`, and `is_sd_mode` tells that Luma3DS runs
/// from the SD card.
#[doc(alias = "main")]
pub fn choose<C: Console>(
    console: &mut C,
    launch: &Launch,
    has_config: bool,
    is_sd_mode: bool,
) -> Result<Choice, C::Error> {
    if launch.boot_type == BootType::FirmLaunch {
        return after_firmware(console, launch, has_config);
    }

    let choice = Choice {
        protect_firm: launch.boot_type != BootType::Ntr,
        ..Choice::default()
    };
    let mut pressed = console.buttons();
    let boot_environment = console.boot_environment();
    if boot_environment != 0
        && has_config
        && let Some(choice) = after_restart(console, choice, boot_environment, pressed)
    {
        return Ok(choice);
    }

    let wants_menu = |pressed: Buttons| {
        !has_config || pressed & (Buttons::SELECT | Buttons::L) == Buttons::SELECT
    };
    let wants_safe_mode = |pressed: Buttons| boot_environment == 0 && pressed == Buttons::SAFE_MODE;
    let safe_mode = Choice {
        protect_firm: choice.protect_firm,
        ..SAFE_MODE
    };

    let pin_mode = console.config().multi_options.get(MultiOption::Pin);
    let has_pin = pin_mode != 0 && console.verify_pin(pin_mode)?;
    if has_pin && !wants_menu(pressed) {
        // Leaves time to press the buttons for the menu or for safe mode after the PIN.
        while console.buttons().intersects(Buttons::PIN) {}
        console.wait_milliseconds(2000);
        pressed = console.buttons();
    }
    if wants_menu(pressed) {
        console.configure(has_pin, pin_mode)?;
        pressed = console.buttons();
    }
    if wants_safe_mode(pressed) {
        return Ok(safe_mode);
    }

    let splash = console.config().multi_options.get(MultiOption::Splash);
    if splash == 1 && console.show_splash() {
        pressed = console.buttons();
    }
    let boots_emunand = console.config().options.contains(Options::AUTOBOOT_EMUNAND);
    if pressed & (Buttons::START | Buttons::L) == Buttons::START {
        console.start_payload(Buttons::empty())?;
        pressed = console.buttons();
    } else if starts_payload(pressed, boots_emunand) {
        console.start_payload(pressed)?;
    }
    if splash == 2 && console.show_splash() {
        pressed = console.buttons();
    }
    if wants_safe_mode(pressed) {
        return Ok(safe_mode);
    }

    if autoboots(console) {
        console.set_up_homebrew_autoboot();
    }
    if !is_sd_mode || boots_emunand == pressed.contains(Buttons::L) {
        return Ok(choice);
    }
    let emunand_index = match pressed & Buttons::DPAD {
        Buttons::UP => 0,
        Buttons::RIGHT => 1,
        Buttons::DOWN => 2,
        Buttons::LEFT => 3,
        _ => console
            .config()
            .multi_options
            .get(MultiOption::DefaultEmunand),
    };
    Ok(Choice {
        nand: NandType::EmuNand,
        emunand_index,
        ..choice
    })
}

/// A running firmware starts another one, with the NAND that it uses itself.
fn after_firmware<C: Console>(
    console: &C,
    launch: &Launch,
    has_config: bool,
) -> Result<Choice, C::Error> {
    if !has_config {
        return Err(PowerOff.into());
    }
    let last = console.config().boot_options;
    Ok(Choice {
        firmware: launch.firmware().ok_or(PowerOff)?,
        nand: nand(last.is_emunand()),
        emunand_index: last.emunand_index(),
        protect_firm: !last.is_ntrcard_boot(),
        ..Choice::default()
    })
}

/// The MCU restarted the console. Unless someone wants something else, the same NAND starts again.
fn after_restart(
    console: &mut impl Console,
    choice: Choice,
    boot_environment: u32,
    pressed: Buttons,
) -> Option<Choice> {
    const AFTER_HOMEBREW: u32 = 1;
    const AFTER_DSI_TITLE: u32 = 3;
    const AFTER_GBA_TITLE: u32 = 7;

    let last = console.config().boot_options;
    let has_twl_autoboot = boot_environment == AFTER_DSI_TITLE && console.has_twl_autoboot();
    if boot_environment == AFTER_GBA_TITLE {
        // GBA titles always run from the SysNAND. The flag gives the EmuNAND back to the user with
        // the restart after this one.
        return Some(Choice {
            no_force: last.is_emunand(),
            ..choice
        });
    }
    if boot_environment == AFTER_HOMEBREW && autoboots(console) {
        console.set_up_homebrew_autoboot();
    }
    let wants_same = pressed.is_empty() && !last.no_force();
    (has_twl_autoboot || wants_same).then(|| Choice {
        nand: nand(last.is_emunand()),
        emunand_index: last.emunand_index(),
        initialize_sd: has_twl_autoboot,
        ..choice
    })
}

const fn nand(is_emunand: bool) -> NandType {
    if is_emunand {
        NandType::EmuNand
    } else {
        NandType::SysNand
    }
}

fn autoboots(console: &impl Console) -> bool {
    let mode = console
        .config()
        .multi_options
        .get(MultiOption::AutobootMode);
    mode != 0
}

/// Whether `pressed` stands for a payload. The directional pad picks one only while it does not pick
/// an EmuNAND.
fn starts_payload(pressed: Buttons, boots_emunand: bool) -> bool {
    let pad_with_l = pressed.intersects(Buttons::DPAD) && boots_emunand;
    let pad_alone = pressed.intersects(Buttons::DPAD) && !boots_emunand;
    let alone = (pressed.intersects(Buttons::PAYLOAD) || pad_alone)
        && !pressed.intersects(Buttons::L | Buttons::R);
    let with_l =
        (pressed.intersects(Buttons::PAYLOAD_WITH_L) || pad_with_l) && pressed.contains(Buttons::L);
    alone || with_l
}

#[cfg(test)]
mod tests {
    extern crate std;

    use std::vec::Vec;

    use luma_config::BootOptions;

    use super::*;
    use crate::BootRomStatus;

    #[derive(Debug, PartialEq)]
    enum Event {
        Autoboot,
        Pin(u32),
        Menu,
        Splash,
        Payload(Buttons),
    }

    #[derive(Default)]
    struct Fake {
        config: Config,
        /// Buttons at each look. The last ones stay down.
        buttons: Vec<Buttons>,
        environment: u32,
        has_twl_autoboot: bool,
        events: Vec<Event>,
    }

    impl Console for Fake {
        type Error = PowerOff;

        fn config(&self) -> &Config {
            &self.config
        }

        fn buttons(&mut self) -> Buttons {
            if self.buttons.len() > 1 {
                self.buttons.remove(0)
            } else {
                self.buttons.first().copied().unwrap_or_default()
            }
        }

        fn boot_environment(&mut self) -> u32 {
            self.environment
        }

        fn wait_milliseconds(&mut self, _: u32) {}

        fn has_twl_autoboot(&mut self) -> bool {
            self.has_twl_autoboot
        }

        fn set_up_homebrew_autoboot(&mut self) {
            self.events.push(Event::Autoboot);
        }

        fn verify_pin(&mut self, mode: u32) -> Result<bool, PowerOff> {
            self.events.push(Event::Pin(mode));
            Ok(true)
        }

        fn configure(&mut self, _: bool, _: u32) -> Result<(), PowerOff> {
            self.events.push(Event::Menu);
            Ok(())
        }

        fn show_splash(&mut self) -> bool {
            self.events.push(Event::Splash);
            true
        }

        fn start_payload(&mut self, buttons: Buttons) -> Result<(), PowerOff> {
            self.events.push(Event::Payload(buttons));
            Ok(())
        }
    }

    impl Fake {
        fn pressing(buttons: &[Buttons]) -> Self {
            Self {
                buttons: buttons.into(),
                ..Self::default()
            }
        }

        fn choose(&mut self) -> Choice {
            let launch = Launch::from_payload_loader(
                c"sdmc:/boot.firm".to_bytes().iter().copied(),
                &BootRomStatus::default(),
            );
            choose(self, &launch, true, true).unwrap()
        }
    }

    const EMUNAND: Options = Options::AUTOBOOT_EMUNAND;

    #[test]
    fn picks_the_nand() {
        let nand = |buttons, options| {
            let mut fake = Fake::pressing(&[buttons]);
            fake.config.options = options;
            fake.config
                .multi_options
                .set(MultiOption::DefaultEmunand, 2);
            let choice = fake.choose();
            (choice.nand, choice.emunand_index)
        };
        assert_eq!(
            nand(Buttons::empty(), Options::empty()),
            (NandType::SysNand, 0)
        );
        assert_eq!(nand(Buttons::L, Options::empty()), (NandType::EmuNand, 2));
        assert_eq!(nand(Buttons::empty(), EMUNAND), (NandType::EmuNand, 2));
        assert_eq!(nand(Buttons::LEFT, EMUNAND), (NandType::EmuNand, 3));
        assert_eq!(nand(Buttons::L, EMUNAND), (NandType::SysNand, 0));
    }

    #[test]
    fn starts_payloads() {
        let events = |buttons, options| {
            let mut fake = Fake::pressing(&[buttons]);
            fake.config.options = options;
            fake.choose();
            fake.events
        };
        let payload = |buttons| std::vec![Event::Payload(buttons)];
        assert_eq!(events(Buttons::START, EMUNAND), payload(Buttons::empty()));
        assert_eq!(events(Buttons::X, EMUNAND), payload(Buttons::X));
        assert_eq!(events(Buttons::UP, Options::empty()), payload(Buttons::UP));
        assert_eq!(events(Buttons::UP, EMUNAND), []);
        assert_eq!(events(Buttons::A, EMUNAND), []);
        let with_l = Buttons::A | Buttons::L;
        assert_eq!(events(with_l, EMUNAND), payload(with_l));
    }

    #[test]
    fn starts_safe_mode_after_the_pin() {
        let mut fake = Fake::pressing(&[Buttons::empty(), Buttons::empty(), Buttons::SAFE_MODE]);
        fake.config.multi_options.set(MultiOption::Pin, 1);
        assert_eq!(fake.choose(), SAFE_MODE);
        assert_eq!(fake.events, [Event::Pin(1)]);
    }

    #[test]
    fn repeats_the_last_start_after_a_restart() {
        let mut fake = Fake {
            environment: 1,
            ..Fake::default()
        };
        fake.config.boot_options = BootOptions::new(true, 3, false, false);
        let choice = fake.choose();
        assert_eq!((choice.nand, choice.emunand_index), (NandType::EmuNand, 3));

        fake.environment = 7;
        let choice = fake.choose();
        assert_eq!((choice.nand, choice.no_force), (NandType::SysNand, true));

        fake.environment = 3;
        fake.has_twl_autoboot = true;
        fake.buttons = std::vec![Buttons::L];
        let choice = fake.choose();
        assert_eq!(
            (choice.nand, choice.initialize_sd),
            (NandType::EmuNand, true)
        );
    }

    #[test]
    fn firmware_launches_need_a_configuration() {
        let launch = Launch::from_firmware("sdmc:/boot.firm".encode_utf16(), *b"00000102");
        let mut fake = Fake::default();
        assert_eq!(choose(&mut fake, &launch, false, true), Err(PowerOff));
        fake.config.boot_options = BootOptions::new(true, 1, false, true);
        let choice = choose(&mut fake, &launch, true, true).unwrap();
        assert_eq!(choice.firmware, FirmwareType::Twl);
        assert_eq!((choice.nand, choice.emunand_index), (NandType::EmuNand, 1));
        assert!(!choice.protect_firm);
    }
}
