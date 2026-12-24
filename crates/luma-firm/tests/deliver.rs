// SPDX-License-Identifier: GPL-3.0-or-later

use luma_abi::crc::{crc16, crc32};
use luma_config::{Config, MultiOption};
use luma_firm::{DeliverArgument, RestartConsole};

struct Console {
    environment: u32,
    memory: [u8; 0x1000],
    new_3ds: bool,
    mcu: Vec<(u8, u8)>,
    cleared: bool,
}

impl Console {
    fn new(environment: u32) -> Self {
        Self {
            environment,
            memory: [0; 0x1000],
            new_3ds: false,
            mcu: Vec::new(),
            cleared: false,
        }
    }

    fn set(&mut self, offset: usize, bytes: &[u8]) {
        self.memory[offset..offset + bytes.len()].copy_from_slice(bytes);
    }

    /// Leaves valid arguments as NS does.
    fn sign(&mut self) {
        self.set(0x438, &0xFFFF_u32.to_le_bytes());
        self.set(0x43C, &[0; 4]);
        let sum = crc32(&self.memory[0x400..0x540]);
        self.set(0x43C, &sum.to_le_bytes());
    }

    /// Leaves the request of a DSi title.
    fn request(&mut self, title: u64, flags: u16) {
        let mut launcher = [0; 0x20];
        launcher[..6].copy_from_slice(b"TLNC\x01\x18");
        launcher[0x10..0x18].copy_from_slice(&title.to_le_bytes());
        launcher[0x18..0x1A].copy_from_slice(&flags.to_le_bytes());
        let sum = crc16(&launcher[8..]);
        launcher[6..8].copy_from_slice(&sum.to_le_bytes());
        for (at, half) in launcher.as_chunks::<2>().0.iter().enumerate() {
            self.set(0xC00 + 8 * at, half);
        }
    }

    fn word(&self, offset: usize) -> u32 {
        u32::from_le_bytes(self.memory[offset..offset + 4].try_into().unwrap())
    }
}

impl RestartConsole for Console {
    fn boot_environment(&mut self) -> u32 {
        self.environment
    }
    fn set_boot_environment(&mut self, value: u32) {
        self.environment = value;
    }
    fn memory(&mut self) -> &mut [u8; 0x1000] {
        &mut self.memory
    }
    fn read_mcu(&mut self, register: u8) -> u8 {
        assert_eq!(self.mcu.last(), Some(&(0x60, 0)));
        assert_eq!(register, 0x61);
        0xFF
    }
    fn write_mcu(&mut self, register: u8, value: u8) {
        self.mcu.push((register, value));
    }
    fn is_new_3ds(&self) -> bool {
        self.new_3ds
    }
    fn clear_adaptive_brightness(&mut self) {
        self.cleared = true;
    }
}

fn config(mode: u32) -> Config {
    let mut config = Config::default();
    config.multi_options.set(MultiOption::AutobootMode, mode);
    config
}

#[test]
fn only_valid_arguments_count() {
    let mut console = Console::new(1);
    console.set(0x500, b"title");
    console.sign();
    let argument = DeliverArgument::load(&mut console);
    assert_eq!(*argument.as_bytes(), console.memory);

    console.memory[0x500] ^= 1;
    let argument = DeliverArgument::load(&mut console);
    assert_eq!(*argument.as_bytes(), [0; 0x1000]);

    console.memory[0x500] ^= 1;
    console.environment = 0;
    let argument = DeliverArgument::load(&mut console);
    assert_eq!(*argument.as_bytes(), [0; 0x1000]);
}

#[test]
fn requests_of_dsi_titles() {
    let mut console = Console::new(3);
    console.request(0, 1);
    let argument = DeliverArgument::load(&mut console);
    assert!(argument.has_twl_autoboot());
    assert!(argument.is_twl_to_ctr_launch());

    console.request(0x0003_0004_4842_4C41, 1);
    let argument = DeliverArgument::load(&mut console);
    assert!(argument.has_twl_autoboot());
    assert!(!argument.is_twl_to_ctr_launch());

    console.memory[0xC00 + 0x60] ^= 1;
    assert!(!DeliverArgument::load(&mut console).has_twl_autoboot());
    console.request(0, 2);
    assert!(!DeliverArgument::load(&mut console).has_twl_autoboot());
}

#[test]
fn homebrew_through_the_home_menu() {
    let mut console = Console::new(0);
    let mut argument = DeliverArgument::load(&mut console);
    assert!(argument.set_up_homebrew_autoboot(&config(1), &mut console));
    assert_eq!(console.environment, 1);
    // Clears the note about a forced shutdown.
    assert_eq!(console.mcu, [(0x60, 0), (0x60, 0), (0x61, 0xFB)]);
    assert_eq!(
        [0x500, 0x504, 0x508, 0x50C, 0x510, 0x514].map(|offset| console.word(offset)),
        [3, 0x98, 0x0D92_1E00, 0x0004_0000, 1, u32::MAX]
    );
    // The next stage accepts it.
    let loaded = DeliverArgument::load(&mut console);
    assert_eq!(loaded, argument);
    // A title that wants to start is not replaced.
    assert!(!argument.set_up_homebrew_autoboot(&config(1), &mut console));
}

#[test]
fn homebrew_through_ns() {
    let mut console = Console::new(1);
    console.new_3ds = true;
    console.sign();
    let mut argument = DeliverArgument::load(&mut console);
    let mut config = config(1);
    config.homebrew_title = 0x0004_0010_0002_0000;
    config.autoboot_uses_ns = 1;
    config.autoboot_memory_type = 9;
    assert!(argument.set_up_homebrew_autoboot(&config, &mut console));
    assert_eq!(console.memory[0x400], 6);
    // A system title is on the NAND.
    assert_eq!(
        [0x440, 0x444, 0x448, 0x44C, 0x460].map(|offset| console.word(offset)),
        [0x0002_0000, 0x0004_0010, 0, 0, 1]
    );
    assert_eq!(console.word(0x500), 0);
}

#[test]
fn dsi_title() {
    let mut console = Console::new(0);
    console.new_3ds = true;
    let mut argument = DeliverArgument::load(&mut console);
    assert!(argument.set_up_homebrew_autoboot(&config(2), &mut console));
    assert_eq!(console.environment, 3);
    assert!(console.cleared);
    let argument = DeliverArgument::load(&mut console);
    assert!(argument.has_twl_autoboot());
    assert_eq!(argument.as_bytes()[0x310..0x318], *b"ALBH\x04\x00\x03\x00");
    assert_eq!(argument.as_bytes()[0x318..0x31A], [0x17, 0]);
}

#[test]
fn nothing_to_start() {
    for (environment, mode, title) in [(3, 1, 0), (0, 0, 0), (0, 3, 0), (0, 1, 1)] {
        let mut console = Console::new(environment);
        let mut argument = DeliverArgument::load(&mut console);
        let mut config = config(mode);
        config.homebrew_title = title;
        assert!(!argument.set_up_homebrew_autoboot(&config, &mut console));
        assert_eq!(console.environment, environment);
        assert_eq!(console.memory, [0; 0x1000]);
    }
}
