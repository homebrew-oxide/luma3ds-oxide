// SPDX-License-Identifier: GPL-3.0-or-later
//! What the libraries need of the console.

use luma_abi::boot::FirmwareType;
use luma_arm9_hw::i2c::Device;
use luma_arm9_hw::power::PowerOff;
use luma_arm9_hw::{input, soc};
use luma_boot::Launch;
use luma_crypto::{Aes, Keys, Sha, pin_hash};
use luma_firm::{EmuNandPatch, FirmwareFiles, Loader, Memory, RestartConsole};
use luma_menu9::chainloader::Payloads;
use luma_menu9::settings::Upgrade;
use luma_menu9::{Buttons, Files, Input, Mcu, PinHasher};
use luma_patches::{FirmVersion, Prototype};
use luma_screen9::{Console, Screens};
use luma_storage::emunand::Patcher;
use luma_storage::{Drive, Storage};

/// Everything but the screens.
pub struct System<'a> {
    pub storage: &'a mut Storage,
    pub input: &'a mut input::Input,
    pub launch: &'a Launch,
    /// First byte that the MCU tells about the console.
    #[doc(alias = "mcuConsoleInfo")]
    pub console_type: u8,
}

impl System<'_> {
    /// Loads firmware and payloads.
    ///
    /// # Safety
    ///
    /// The rules of [`Memory::of_console`] count as long as the result exists.
    pub unsafe fn loader(&mut self) -> Loader<'static, &mut Self> {
        Loader {
            // SAFETY: forwarded to the caller.
            memory: unsafe { Memory::of_console() },
            files: self,
            aes: Aes::new(),
            sha: Sha::new(),
            keys: &Keys::BUILT_IN,
            model: soc::Model::detect(),
        }
    }
}

impl Files for System<'_> {
    fn size(&mut self, path: &str) -> usize {
        self.storage.size(path).unwrap_or(0) as usize
    }

    fn read(&mut self, path: &str, buffer: &mut [u8]) -> usize {
        self.storage.read(path, buffer).unwrap_or(0)
    }

    fn write(&mut self, path: &str, content: &[u8]) -> bool {
        self.storage.write(path, content).is_ok()
    }

    fn delete(&mut self, path: &str) -> bool {
        self.storage.remove(path).is_ok()
    }

    fn for_each(&mut self, folder: &str, entry: &mut dyn FnMut(&str) -> bool) -> bool {
        self.storage.for_each(folder, entry).is_ok()
    }

    fn find(&mut self, folder: &str, pattern: &str, found: &mut dyn FnMut(&str)) {
        if let Ok(Some(entry)) = self.storage.find(folder, pattern) {
            found(&entry.name);
        }
    }
}

impl FirmwareFiles for &mut System<'_> {
    fn size(&mut self, path: &str) -> usize {
        Files::size(*self, path)
    }

    fn read(&mut self, path: &str, buffer: &mut [u8]) -> usize {
        Files::read(*self, path, buffer)
    }

    fn mount_ctrnand(&mut self) -> bool {
        self.storage.mount(Drive::CtrNand).is_ok()
    }

    fn read_firmware(&mut self, kind: FirmwareType, buffer: &mut [u8]) -> Option<u32> {
        let new_3ds = soc::is_new_3ds();
        let version = self.storage.read_firmware(kind, new_3ds, buffer).ok()?;
        Some(version.0)
    }
}

// The start goes on without an answer of the MCU, as there is nothing to do about it.
impl Mcu for System<'_> {
    fn read_registers(&mut self, register: u8, output: &mut [u8]) {
        let _ = Device::MCU.read(register, output);
    }

    fn write_registers(&mut self, register: u8, input: &[u8]) {
        let _ = Device::MCU.write(register, input);
    }
}

impl Input for System<'_> {
    fn wait(&mut self) -> Result<Buttons, PowerOff> {
        self.input.wait()
    }

    fn wait_in_menu(&mut self) -> Result<Buttons, PowerOff> {
        self.input.wait_in_menu()
    }

    fn pressed(&mut self) -> Buttons {
        Buttons::pressed()
    }
}

impl PinHasher for System<'_> {
    fn hash(&mut self, block: &[u8; 16]) -> [u8; 32] {
        let cid = self.storage.nand_identification().unwrap_or_default();
        pin_hash(&mut Aes::new(), &mut Sha::new(), cid, block)
    }
}

impl Upgrade for System<'_> {
    fn upgrade(&mut self) {
        let path = self.launch.file_path.split(|&byte| byte == 0).next();
        let path = path.and_then(|path| str::from_utf8(path).ok());
        let _ = self
            .storage
            .upgrade(path.unwrap_or_default(), self.console_type);
    }
}

impl Payloads for System<'_> {
    fn load(&mut self, path: &str) -> Option<bool> {
        // SAFETY: no firmware is loaded yet, and nobody draws on the screens until this returns.
        unsafe { self.loader() }.load_payload(path)
    }
}

/// What a restart leaves for the next firmware.
pub struct Restart<'a> {
    /// The memory from 0x20000000 on.
    pub memory: &'a mut [u8; 0x1000],
    pub screens: &'a mut Screens<Console>,
}

impl RestartConsole for Restart<'_> {
    fn boot_environment(&mut self) -> u32 {
        soc::boot_environment()
    }

    fn set_boot_environment(&mut self, value: u32) {
        soc::set_boot_environment(value);
    }

    fn memory(&mut self) -> &mut [u8; 0x1000] {
        self.memory
    }

    fn read_mcu(&mut self, register: u8) -> u8 {
        Device::MCU.read_register(register).unwrap_or(0xFF)
    }

    fn write_mcu(&mut self, register: u8, value: u8) {
        let _ = Device::MCU.write_register(register, value);
    }

    fn is_new_3ds(&self) -> bool {
        soc::is_new_3ds()
    }

    fn clear_adaptive_brightness(&mut self) {
        self.screens.zero_fill_backlight_registers();
    }
}

/// Patches for the EmuNAND that the storage uses, if any.
pub struct EmuNand(pub Option<Patcher>);

impl EmuNandPatch for EmuNand {
    fn patch(&mut self, process9: &mut [u8], version: FirmVersion) -> u32 {
        self.0.map_or(1, |patcher| patcher.patch(process9, version))
    }

    fn patch_prototype(&mut self, process9: &mut [u8], prototype: Prototype) -> u32 {
        self.0
            .map_or(1, |patcher| patcher.patch_prototype(process9, prototype))
    }
}
