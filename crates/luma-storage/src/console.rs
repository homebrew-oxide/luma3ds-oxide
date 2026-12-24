// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH

use luma_arm9_hw::i2c::Device;
use luma_arm9_hw::soc::Model;
use luma_crypto::{AesRegisters, ShaRegisters};

use crate::Hardware;

/// The console that runs this code.
#[derive(Clone, Copy, Debug)]
pub struct Console;

/// Decrypted secrets that the boot ROM leaves in the ITCM.
const DEVICE_ID: usize = 0x01FF_B804;
const OTP: usize = 0x1001_2000;
/// Where boot9strap copies the boot ROMs. The linker script keeps the program away from there.
const BOOT_ROMS: [usize; 2] = [0x0808_0000, 0x0809_0000];
const BOOT_ROM_SIZE: usize = 0x1_0000;

impl Hardware for Console {
    type Sdmmc = luma_sdmmc::Hardware;
    type Aes = AesRegisters;
    type Sha = ShaRegisters;

    fn sdmmc(&mut self) -> luma_sdmmc::Hardware {
        luma_sdmmc::Hardware
    }

    fn aes(&mut self) -> AesRegisters {
        AesRegisters
    }

    fn sha(&mut self) -> ShaRegisters {
        ShaRegisters
    }

    fn model(&self) -> Model {
        Model::detect()
    }

    fn clock(&mut self) -> [u8; 8] {
        const CLOCK: u8 = 0x30;
        let mut clock = [0; 8];
        // Without an answer the files get the first possible time.
        let _ = Device::MCU.read(CLOCK, &mut clock);
        clock
    }

    fn device_id(&mut self) -> u32 {
        // SAFETY: the ITCM is there on every console, and nobody writes to this part of it.
        unsafe { core::ptr::with_exposed_provenance::<u32>(DEVICE_ID).read_volatile() }
    }

    fn otp(&mut self) -> [u8; 0x100] {
        let mut otp = [0; 0x100];
        for (index, bytes) in otp.as_chunks_mut().0.iter_mut().enumerate() {
            let address = OTP + index * size_of::<u32>();
            // SAFETY: the area has 0x100 bytes, reads as words, and reading changes nothing.
            let word =
                unsafe { core::ptr::with_exposed_provenance::<u32>(address).read_volatile() };
            *bytes = word.to_le_bytes();
        }
        otp
    }

    fn read_eeprom(&mut self, output: &mut [u8]) {
        // The backup has zeros instead of what the chip does not tell.
        let _ = Device::EEPROM.read(0, output);
    }

    fn boot_roms() -> [&'static [u8]; 2] {
        BOOT_ROMS.map(|address| {
            let start = core::ptr::with_exposed_provenance(address);
            // SAFETY: this is memory of the ARM9 behind the program, which the linker script
            // checks, and before its stack. So nothing changes it while the first stage runs.
            unsafe { core::slice::from_raw_parts(start, BOOT_ROM_SIZE) }
        })
    }
}
