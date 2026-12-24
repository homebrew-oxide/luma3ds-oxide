// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! Firmware for DSi, DS and GBA titles.

use luma_config::Options;
use luma_crypto::Registers;
use luma_patches::*;

use crate::native::{Failures, find_process9};
use crate::{Firmware, FirmwareFiles, Loader, Result, Start, image};

/// Entry point behind the loader that decrypts the section of the ARM9.
const NEW_3DS_ENTRY: u32 = 0x0801_301C;

impl<F: FirmwareFiles, A: Registers, H: Registers> Loader<'_, F, A, H> {
    #[doc(alias = "patchTwlFirm")]
    pub(crate) fn patch_twl(&mut self, firmware: &Firmware, start: &Start<'_>) -> Result<Failures> {
        let new_3ds = self.model.new_3ds;
        let version = firmware.version;
        // Firmware below 3.0 starts without any change.
        if !new_3ds && version < FirmVersion(0xC) {
            return Ok(Failures::default());
        }
        let options = start.config.options;
        let mut failures = self.patch_legacy(options, |process9, failures| {
            failures.add(patch_twl_signature_checks(process9));
            failures.add(patch_twl_logo_checks(process9));
            failures.add(patch_twl_whitelist_checks(process9));
            if new_3ds || version > FirmVersion(0x11) {
                failures.add(patch_twl_flashcart_checks(process9, version));
            } else if version == FirmVersion(0x11) {
                failures.add(patch_old_twl_flashcart_checks(process9));
            }
            failures.add(patch_twl_sha_checks(process9));
        })?;
        failures.add(self.patch_legacy_kernels());
        self.merge_modules(firmware, options)?;
        image::drop_first_section(self.memory.firm);
        Ok(failures)
    }

    #[doc(alias = "patchAgbFirm")]
    pub(crate) fn patch_agb(&mut self, firmware: &Firmware, start: &Start<'_>) -> Result<Failures> {
        let options = start.config.options;
        let mut failures = self.patch_legacy(options, |process9, failures| {
            if options.contains(Options::SHOW_GBA_BOOT_SCREEN) {
                failures.add(patch_agb_boot_splash(process9));
            }
        })?;
        failures.add(self.patch_legacy_kernels());
        if options.contains(Options::EXTERNAL_FIRMWARE_AND_MODULES) {
            self.merge_modules(firmware, options)?;
            image::drop_first_section(self.memory.firm);
        }
        Ok(failures)
    }

    /// Patches the section of the ARM9.
    fn patch_legacy(
        &mut self,
        options: Options,
        patch_process9: impl FnOnce(&mut [u8], &mut Failures),
    ) -> Result<Failures> {
        self.decrypt_arm9(3, NEW_3DS_ENTRY)?;
        let section = image::section(self.memory.firm, 3);
        let (kernel, process9) = find_process9(section, None)?;
        let mut failures = Failures::default();
        failures.add(patch_legacy_signature_checks(
            &mut section[process9.code.clone()],
        ));
        patch_process9(&mut section[process9.code], &mut failures);
        if options.contains(Options::PATCH_UNITINFO) {
            let kernel = &mut section[kernel];
            failures.add(patch_unitinfo_value(kernel, self.model.developer));
        }
        Ok(failures)
    }

    fn patch_legacy_kernels(&mut self) -> luma_patches::Result {
        let ranges = [1, 2].map(|index| image::section_range(self.memory.firm, index));
        let sections = self.memory.firm.get_disjoint_mut(ranges);
        let [first, second] = sections.map_err(|_| PatchError)?;
        patch_legacy_kernel11(first, second)
    }
}
