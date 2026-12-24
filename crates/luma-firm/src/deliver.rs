// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! What the running firmware leaves in memory for the one after a restart.

use core::ops::Range;

use luma_abi::crc::{crc16, crc32};
use luma_config::{Config, DEFAULT_HOMEBREW_TITLE, MultiOption};

const SIZE: usize = 0x1000;
/// Bytes that firmware for DSi titles sees. The memory has them in other places then.
const LEGACY_SIZE: usize = 0x400;

/// Which title the DSi launcher starts.
const TWL_LAUNCHER: Range<usize> = 0x300..0x400;
const TWL_LAUNCHER_MAGIC: [u8; 4] = *b"TLNC";
/// Title that the launcher starts.
const TWL_TITLE: usize = 0x310;
const TWL_FLAGS: usize = 0x318;

/// Memory layout of the system.
const MEMORY_TYPE: usize = 0x400;
/// The part that the checksum covers.
const CHECKED: Range<usize> = 0x400..0x540;
const MARK: usize = 0x438;
const CHECKSUM: usize = 0x43C;
/// Title that NS starts, its medium, and whether it starts one.
const NS_TITLE: usize = 0x440;
const NS_MEDIUM: usize = 0x448;
const NS_FLAGS: usize = 0x460;
/// Argument of the HOME Menu.
#[doc(alias = "HMSysMenuArg")]
const HOME_MENU: usize = 0x500;

/// Register that chooses one of the free bytes of the MCU, and the register with that byte.
const MCU_FREE_SELECT: u8 = 0x60;
const MCU_FREE_DATA: u8 = 0x61;
/// The power button was held until the console went off.
const FORCED_SHUTDOWN: u8 = 1 << 2;

/// Values of the register that survives a restart.
const RESTARTED: u32 = 1;
const RESTARTED_FROM_DSI_TITLE: u32 = 3;

/// What the console has to offer for a restart.
pub trait RestartConsole {
    /// See [`luma_arm9_hw::soc::boot_environment`].
    fn boot_environment(&mut self) -> u32;
    fn set_boot_environment(&mut self, value: u32);
    /// The memory from 0x20000000 on.
    fn memory(&mut self) -> &mut [u8; SIZE];
    fn read_mcu(&mut self, register: u8) -> u8;
    fn write_mcu(&mut self, register: u8, value: u8);
    fn is_new_3ds(&self) -> bool;
    /// Has the ARM11 clear the registers of the New 3DS for the brightness that follows the
    /// picture.
    #[doc(alias = "zerofillN3dsAblRegisters")]
    fn clear_adaptive_brightness(&mut self);
}

/// The arguments for the next start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeliverArgument([u8; SIZE]);

impl DeliverArgument {
    /// Reads what the last firmware left. Whatever is not valid is zero.
    ///
    /// The memory keeps it only until something else uses it, so this has to happen early.
    #[doc(alias = "loadDeliverArg")]
    pub fn load(console: &mut impl RestartConsole) -> Self {
        let mut argument = Self([0; SIZE]);
        let environment = console.boot_environment();
        // The console was off.
        if environment & 1 == 0 {
            return argument;
        }
        let memory = console.memory();
        if environment >> 1 == 0 {
            argument.0 = *memory;
            let is_valid =
                argument.word(MARK) == 0xFFFF && argument.word(CHECKSUM) == argument.checksum();
            if !is_valid {
                argument.0.fill(0);
            }
            return argument;
        }

        let halves = argument.0[..LEGACY_SIZE].as_chunks_mut::<2>().0;
        for (half, place) in halves.iter_mut().zip(memory.as_chunks::<8>().0) {
            half.copy_from_slice(&place[..2]);
        }
        let launcher = &mut argument.0[TWL_LAUNCHER];
        let data = launcher[8..].get(..launcher[5].into());
        let is_valid = launcher.starts_with(&TWL_LAUNCHER_MAGIC)
            && data.is_some_and(|data| crc16(data).to_le_bytes() == launcher[6..8]);
        if !is_valid {
            launcher.fill(0);
        }
        argument
    }

    /// Leaves the arguments for the firmware. After a cold start, the console then looks like one
    /// that a firmware for 3DS titles restarted.
    #[doc(alias = "commitDeliverArg")]
    pub fn commit(&mut self, console: &mut impl RestartConsole) {
        let mut environment = console.boot_environment();
        if environment & 1 == 0 {
            environment = RESTARTED;
            console.set_boot_environment(environment);
        }
        if environment >> 1 == 0 {
            self.set(MARK, 0xFFFF_u32.to_le_bytes());
            self.set(CHECKSUM, self.checksum().to_le_bytes());
            *console.memory() = self.0;
        } else {
            let places = console.memory().as_chunks_mut::<8>().0;
            for (half, place) in self.0[..LEGACY_SIZE].as_chunks::<2>().0.iter().zip(places) {
                place[..2].copy_from_slice(half);
            }
        }
    }

    pub const fn as_bytes(&self) -> &[u8; SIZE] {
        &self.0
    }

    /// Whether a DSi title asked for another title.
    #[doc(alias = "hasValidTlncAutobootParams")]
    pub fn has_twl_autoboot(&self) -> bool {
        self.0[TWL_LAUNCHER].starts_with(&TWL_LAUNCHER_MAGIC) && self.0[TWL_FLAGS] & 1 != 0
    }

    /// Whether the title in [`Self::has_twl_autoboot`] stands for the HOME Menu or for the system
    /// settings of the 3DS.
    #[doc(alias = "isTwlToCtrLaunch")]
    pub fn is_twl_to_ctr_launch(&self) -> bool {
        let title = u64::from_le_bytes(self.array(TWL_TITLE));
        matches!(title & !0xFF, 0 | 0x0003_0015_484E_4200)
    }

    /// Prepares the start of the title that the options name, and commits that. Returns `false`
    /// without a change if there is no such option or if the firmware already wants another title.
    #[doc(alias = "configureHomebrewAutoboot")]
    pub fn set_up_homebrew_autoboot(
        &mut self,
        config: &Config,
        console: &mut impl RestartConsole,
    ) -> bool {
        let environment = console.boot_environment();
        if environment >> 1 != 0 {
            return false;
        }
        // NS always leaves valid arguments. These parts are empty unless they are for a title.
        let is_unused = [0..0x410, 0x440..0x540, 0xD50..SIZE]
            .into_iter()
            .all(|part| self.0[part].iter().all(|&byte| byte == 0));
        if environment == RESTARTED && !is_unused {
            return false;
        }

        let is_ready = match config.multi_options.get(MultiOption::AutobootMode) {
            1 => self.set_up_homebrew(config, console),
            2 => {
                self.set_up_dsi_title(config.twl_autoboot_title, console);
                true
            }
            _ => false,
        };
        if is_ready {
            self.commit(console);
        }
        is_ready
    }

    #[doc(alias = "configureHomebrewAutobootCtr")]
    fn set_up_homebrew(&mut self, config: &Config, console: &mut impl RestartConsole) -> bool {
        const HOME_MENU_ID: u32 = 0x98;
        const START_TITLE: u32 = 3;

        let title = match config.homebrew_title {
            0 => DEFAULT_HOMEBREW_TITLE,
            title => title,
        };
        // Not a 3DS title.
        if title >> 46 != 0x10 {
            return false;
        }
        let types = if console.is_new_3ds() {
            [6, 7, 7, 7, 7]
        } else {
            [0, 2, 3, 4, 5]
        };
        let index = usize::from(config.autoboot_memory_type);
        self.0[MEMORY_TYPE] = types.get(index).copied().unwrap_or(types[0]);

        // Neither a system title nor one from the download play.
        let category = title >> 32 & 0xFFFF;
        let is_on_sd = category & 0x10 == 0 && category != 1;

        if config.autoboot_uses_ns == 0 {
            // Looks like a request of the HOME Menu to itself.
            self.set(HOME_MENU, START_TITLE.to_le_bytes());
            self.set(HOME_MENU + 4, HOME_MENU_ID.to_le_bytes());
            self.set(HOME_MENU + 8, title.to_le_bytes());
            self.set(HOME_MENU + 0x10, u32::from(is_on_sd).to_le_bytes());
            // Keep the parental control of the 3D effect as it is.
            self.set(HOME_MENU + 0x14, (-1_i32).to_le_bytes());
        } else {
            self.set(NS_TITLE, title.to_le_bytes());
            self.set(NS_MEDIUM, u64::from(is_on_sd).to_le_bytes());
            self.set(NS_FLAGS, 1_u32.to_le_bytes());
        }

        // After a forced shutdown, the system module for the MCU acts as if someone still held the
        // power button when the console was not off in between. NS would panic then, and the same
        // would happen with every start.
        console.write_mcu(MCU_FREE_SELECT, 0);
        let flags = console.read_mcu(MCU_FREE_DATA);
        console.write_mcu(MCU_FREE_SELECT, 0);
        console.write_mcu(MCU_FREE_DATA, flags & !FORCED_SHUTDOWN);

        console.set_boot_environment(RESTARTED);
        true
    }

    /// Looks like a DSi title that restarts into another one. NS then does the rest.
    #[doc(alias = "configureHomebrewAutobootTwl")]
    fn set_up_dsi_title(&mut self, title: u64, console: &mut impl RestartConsole) {
        const VERSION: u8 = 1;
        const CHECKED_SIZE: u8 = 0x18;
        const VALID: u16 = 1 << 0;
        const FROM_NAND: u16 = 3 << 1;
        const SKIP_LOGO: u16 = 1 << 4;

        self.0[..TWL_LAUNCHER.end].fill(0);
        self.set(TWL_LAUNCHER.start, TWL_LAUNCHER_MAGIC);
        self.set(TWL_LAUNCHER.start + 4, [VERSION, CHECKED_SIZE]);
        self.set(TWL_TITLE, title.to_le_bytes());
        self.set(TWL_FLAGS, (SKIP_LOGO | FROM_NAND | VALID).to_le_bytes());
        let checked = &self.0[TWL_LAUNCHER][8..][..CHECKED_SIZE.into()];
        self.set(TWL_LAUNCHER.start + 6, crc16(checked).to_le_bytes());

        // The screens keep the features of the New 3DS while DSi titles run, but the system does
        // not set them up for that. Without this, the picture flickers in all colors.
        if console.is_new_3ds() {
            console.clear_adaptive_brightness();
        }
        console.set_boot_environment(RESTARTED_FROM_DSI_TITLE);
    }

    fn array<const LENGTH: usize>(&self, offset: usize) -> [u8; LENGTH] {
        core::array::from_fn(|index| self.0[offset + index])
    }

    fn word(&self, offset: usize) -> u32 {
        u32::from_le_bytes(self.array(offset))
    }

    fn set<const LENGTH: usize>(&mut self, offset: usize, bytes: [u8; LENGTH]) {
        self.0[offset..offset + LENGTH].copy_from_slice(&bytes);
    }

    /// The checksum with zero in its own place.
    fn checksum(&self) -> u32 {
        let mut checked = [0; CHECKED.end - CHECKED.start];
        checked.copy_from_slice(&self.0[CHECKED]);
        checked[CHECKSUM - CHECKED.start..][..4].fill(0);
        crc32(&checked)
    }
}
