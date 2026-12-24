// SPDX-License-Identifier: GPL-3.0-or-later

use std::collections::{BTreeMap, VecDeque};

use luma_abi::boot::BootType;
use luma_config::{McuData, PinData};
use luma_ini::Build;
use luma_menu9::chainloader::{self, Payloads};
use luma_menu9::config_menu::{self, Context};
use luma_menu9::settings::{Settings, Upgrade};
use luma_menu9::{Buttons, Error, Files, Input, Mcu, PinHasher, PowerOff, pin};
use luma_screen9::{Chip, FRAME_SIZE, Panel, Request, Screens};

const BUILD: Build = Build {
    version: (13, 5, 0),
    commit_hash: 0,
    is_release: true,
};

struct Lcd(Box<[u8; FRAME_SIZE]>);

impl Panel for Lcd {
    fn request(&mut self, _: Request) {}
    fn write_register(&mut self, _: Chip, _: u8, _: u8) {}
    fn wait(&mut self, _: u32) {}
    fn is_powered(&mut self) -> bool {
        true
    }
    fn frame(&mut self, _: bool) -> &mut [u8; FRAME_SIZE] {
        &mut self.0
    }
}

fn screens() -> Screens<Lcd> {
    let frame = vec![0; FRAME_SIZE].into_boxed_slice().try_into().unwrap();
    Screens::new(Lcd(frame), false)
}

#[derive(Default)]
struct System {
    files: BTreeMap<String, Vec<u8>>,
    buttons: VecDeque<Buttons>,
    mcu: [u8; 8],
    upgrades: u32,
}

impl System {
    fn press(&mut self, buttons: &[Buttons]) {
        self.buttons = buttons.iter().copied().collect();
    }

    fn payload(&mut self, name: &str) {
        self.files.insert(format!("payloads/{name}"), Vec::new());
    }
}

impl Files for System {
    fn size(&mut self, path: &str) -> usize {
        self.files.get(path).map_or(0, Vec::len)
    }
    fn read(&mut self, path: &str, buffer: &mut [u8]) -> usize {
        match self.files.get(path) {
            Some(data) if data.len() <= buffer.len() => {
                buffer[..data.len()].copy_from_slice(data);
                data.len()
            }
            _ => 0,
        }
    }
    fn write(&mut self, path: &str, content: &[u8]) -> bool {
        self.files.insert(path.into(), content.to_vec());
        true
    }
    fn delete(&mut self, path: &str) -> bool {
        self.files.remove(path).is_some()
    }
    fn for_each(&mut self, folder: &str, entry: &mut dyn FnMut(&str) -> bool) -> bool {
        let prefix = format!("{folder}/");
        for name in self
            .files
            .keys()
            .filter_map(|path| path.strip_prefix(&prefix))
        {
            if !entry(name) {
                break;
            }
        }
        true
    }
    fn find(&mut self, folder: &str, pattern: &str, found: &mut dyn FnMut(&str)) {
        let (start, end) = pattern.split_once('*').unwrap();
        self.for_each(folder, &mut |name| {
            let fits = name.starts_with(start) && name.ends_with(end);
            if fits {
                found(name);
            }
            !fits
        });
    }
}

impl Input for System {
    fn wait(&mut self) -> Result<Buttons, PowerOff> {
        self.buttons.pop_front().ok_or(PowerOff)
    }
    fn wait_in_menu(&mut self) -> Result<Buttons, PowerOff> {
        self.wait()
    }
    fn pressed(&mut self) -> Buttons {
        Buttons::empty()
    }
}

impl Mcu for System {
    fn read_registers(&mut self, _: u8, output: &mut [u8]) {
        output.copy_from_slice(&self.mcu);
    }
    fn write_registers(&mut self, register: u8, input: &[u8]) {
        if register == 0x61 {
            self.mcu.copy_from_slice(input);
        }
    }
}

impl PinHasher for System {
    fn hash(&mut self, block: &[u8; 16]) -> [u8; 32] {
        std::array::from_fn(|index| block[index % 16])
    }
}

impl Payloads for System {
    fn load(&mut self, path: &str) -> Option<bool> {
        self.files.contains_key(path).then_some(false)
    }
}

impl Upgrade for System {
    fn upgrade(&mut self) {
        self.upgrades += 1;
    }
}

#[test]
fn a_first_start_writes_both_places() {
    let (mut screens, mut system) = (screens(), System::default());
    let mut settings = Settings::load(&mut screens, &mut system, BUILD.version);
    assert!(settings.is_missing());
    assert_eq!(system.upgrades, 1);
    let data: McuData = bytemuck::cast(system.mcu);
    assert!(data.is_valid());

    system.press(&[Buttons::START]);
    let context = Context {
        build: BUILD,
        boot_type: BootType::Boot9strap,
        sd: true,
        emunand: false,
        new_3ds: false,
    };
    let launch = config_menu::run(&mut screens, &mut system, &mut settings, &context, false, 0);
    assert!(matches!(launch, Ok(None)));
    let text = String::from_utf8(system.files["config.ini"].clone()).unwrap();
    assert!(text.contains("\nshow_system_settings_string = 1\n"));

    let again = Settings::load(&mut screens, &mut system, BUILD.version);
    assert!(!again.is_missing());
    assert_eq!(system.upgrades, 1);
}

#[test]
fn a_pin_is_bound_to_its_length() {
    let (mut screens, mut system) = (screens(), System::default());
    let digits = [Buttons::A, Buttons::UP, Buttons::X, Buttons::B];
    system.press(&digits);
    pin::create(&mut screens, &mut system, false, 1).unwrap();
    let data: PinData = bytemuck::pod_read_unaligned(&system.files["pin.bin"]);
    assert_eq!(data.hash[..5], *b"AUXB\0");

    system.press(&digits);
    assert!(matches!(
        pin::verify(&mut screens, &mut system, 1),
        Ok(true)
    ));
    assert!(matches!(
        pin::verify(&mut screens, &mut system, 2),
        Ok(false)
    ));

    system.press(&[
        Buttons::A,
        Buttons::A,
        Buttons::A,
        Buttons::A,
        Buttons::START,
    ]);
    assert!(matches!(
        pin::verify(&mut screens, &mut system, 1),
        Err(Error::PowerOff)
    ));

    system.files.get_mut("pin.bin").unwrap().push(0);
    assert!(matches!(
        pin::verify(&mut screens, &mut system, 1),
        Ok(false)
    ));
}

#[test]
fn the_chainloader_takes_the_payload_of_a_key_or_of_the_menu() {
    let (mut screens, mut system) = (screens(), System::default());
    for name in ["a_first.firm", "second.firm", ".hidden.firm", "other.bin"] {
        system.payload(name);
    }

    let launch = chainloader::choose(&mut screens, &mut system, Buttons::A, true).unwrap();
    assert_eq!(
        launch.unwrap().path.as_str(),
        "sdmc:/luma/payloads/a_first.firm"
    );

    system.press(&[Buttons::DOWN, Buttons::A]);
    let launch = chainloader::choose(&mut screens, &mut system, Buttons::empty(), false).unwrap();
    assert_eq!(
        launch.unwrap().path.as_str(),
        "nand:/rw/luma/payloads/second.firm"
    );

    system.press(&[Buttons::START]);
    let launch = chainloader::choose(&mut screens, &mut system, Buttons::empty(), true).unwrap();
    assert!(launch.is_none());

    let launch = chainloader::choose(&mut screens, &mut system, Buttons::B, true).unwrap();
    assert!(launch.is_none());
}
