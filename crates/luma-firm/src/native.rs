// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! Firmware for 3DS titles, for the safe mode and for updates.

use core::ops::Range;

use luma_abi::IS_FOR_EXPLOIT_DEVELOPMENT;
use luma_abi::boot::{FirmwareType, NandType};
use luma_config::Options;
use luma_crypto::{Registers, decrypt_arm9_section};
use luma_headers::Cxi;
use luma_patches::*;

use crate::{Error, Firmware, FirmwareFiles, Loader, Result, Start, image};

/// Entry point behind the loader that decrypts the section of the ARM9.
const NEW_3DS_ENTRY: u32 = 0x0801_B01C;
/// Lowest version with our kernel extension on the old models: system version 5.0.
pub(crate) const FIRST_WITH_EXTENSION: FirmVersion = FirmVersion(0x25);

/// Makes a firmware use a copy of the NAND on the SD card.
pub trait EmuNandPatch {
    /// Returns how many patches did not fit.
    #[doc(alias = "patchEmuNand")]
    fn patch(&mut self, process9: &mut [u8], version: FirmVersion) -> u32;
    /// Returns how many patches did not fit.
    #[doc(alias = "patchProtoEmuNand")]
    fn patch_prototype(&mut self, process9: &mut [u8], prototype: Prototype) -> u32;
}

/// What the exception handlers have to know about the patched firmware.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Patched {
    /// Address of the breakpoint in `svcBreak` of the kernel of the ARM9, for
    /// [`luma_arm9_hw::exceptions::set_svc_break_address`].
    #[doc(alias = "arm9ExceptionHandlerSvcBreakAddress")]
    pub supervisor_break: Option<u32>,
}

/// Counts the patches that did not fit.
#[derive(Default)]
pub(crate) struct Failures {
    pub count: u32,
    pub patched: Patched,
}

impl Failures {
    pub fn add(&mut self, result: luma_patches::Result) {
        self.count += u32::from(result.is_err());
    }

    pub fn add_supervisor_break(&mut self, result: luma_patches::Result<u32>) {
        self.patched.supervisor_break = result.ok();
        self.add(result.map(drop));
    }
}

/// Finds the kernel of the ARM9 and the code of Process9 in their section.
pub(crate) fn find_process9(
    section: &[u8],
    prototype: Option<Prototype>,
) -> Result<(Range<usize>, Process9)> {
    let process9 = Process9::find(section, prototype).map_err(|_| Error::Process9)?;
    // Process9 has two headers in front of its code, and the kernel ends there.
    let headers = size_of::<Cxi>() + 0x200;
    let kernel_size = process9.code.start.checked_sub(headers);
    Ok((0..kernel_size.ok_or(Error::Process9)?, process9))
}

impl<F: FirmwareFiles, A: Registers, H: Registers> Loader<'_, F, A, H> {
    /// Applies all patches and puts the system modules to their place.
    ///
    /// The firmware may only start if this succeeds.
    pub fn patch(
        &mut self,
        firmware: &Firmware,
        start: &Start<'_>,
        emunand: &mut impl EmuNandPatch,
    ) -> Result<Patched> {
        let failures = match firmware.kind {
            FirmwareType::Native => self.patch_native(firmware, start, emunand),
            FirmwareType::Twl => self.patch_twl(firmware, start),
            FirmwareType::Agb => self.patch_agb(firmware, start),
            FirmwareType::Safe | FirmwareType::SystemUpdater | FirmwareType::Native1x2x => {
                self.patch_old_native(start)
            }
            FirmwareType::NativePrototype => self.patch_prototype(firmware, start, emunand),
        }?;
        match failures.count {
            0 => Ok(failures.patched),
            count => Err(Error::FailedPatches(count)),
        }
    }

    /// Decrypts the section of the ARM9 and skips the loader that otherwise does it. Only firmware
    /// for the New 3DS is encrypted.
    pub(crate) fn decrypt_arm9(&mut self, section: usize, entry: u32) -> Result {
        if self.model.new_3ds {
            let section = image::section(self.memory.firm, section);
            decrypt_arm9_section(&mut self.aes, self.keys, self.model, section)?;
            image::set_arm9_entry(self.memory.firm, entry);
        }
        Ok(())
    }

    #[doc(alias = "patchNativeFirm")]
    fn patch_native(
        &mut self,
        firmware: &Firmware,
        start: &Start<'_>,
        emunand: &mut impl EmuNandPatch,
    ) -> Result<Failures> {
        let model = self.model;
        let version = firmware.version;
        let options = start.config.options;
        let patches_unitinfo = options.contains(Options::PATCH_UNITINFO);
        // The numbers of the two models differ.
        let is_from = |old, new| version >= FirmVersion(if model.new_3ds { new } else { old });
        let mut failures = Failures::default();

        self.decrypt_arm9(2, NEW_3DS_ENTRY)?;
        let kernel_address = image::header(self.memory.firm).sections[2].address;
        let section = image::section(self.memory.firm, 2);
        let (kernel, Process9 { code, address }) = find_process9(section, None)?;

        let process9 = &mut section[code];
        failures.add(patch_signature_checks(process9));
        if start.choice.nand != NandType::SysNand {
            failures.count += emunand.patch(process9, version);
        } else if start.choice.protect_firm {
            failures.add(patch_firm_writes(process9));
        }
        if !IS_FOR_EXPLOIT_DEVELOPMENT {
            let patch = &start.launch_patch;
            failures.add(patch_firmware_launches(
                process9, address, patch, start.path,
            ));
        }
        if !model.developer {
            failures.add(patch_zero_key_ncch_check(process9));
            failures.add(patch_nand_ncch_check(process9));
        }
        // System version 11.0.
        if is_from(0x52, 0x21) {
            failures.add(patch_title_version_checks(process9, version));
        }
        // System version 11.8.
        if patches_unitinfo && is_from(0x64, 0x35) {
            failures.add(patch_ticket_wrapper(process9, version));
        }
        if patches_unitinfo && !model.developer {
            failures.add(patch_developer_common_key_check(process9));
        }
        failures.add(patch_access_checks(process9));

        let kernel = &mut section[kernel];
        if patches_unitinfo {
            failures.add(patch_unitinfo_value(kernel, model.developer));
        }
        failures.add(patch_exception_handlers(kernel));
        failures.add_supervisor_break(patch_supervisor_break(kernel, kernel_address));
        failures.add(patch_panic(kernel));

        if !IS_FOR_EXPLOIT_DEVELOPMENT && (model.new_3ds || version >= FIRST_WITH_EXTENSION) {
            self.install_extension(start, start.choice.initialize_sd, &mut failures)?;
        }
        self.merge_modules(firmware, options)?;
        image::drop_first_section(self.memory.firm);
        Ok(failures)
    }

    /// Versions 1.x and 2.x, the safe mode and the updater.
    #[doc(alias = "patch1x2xNativeAndSafeFirm")]
    fn patch_old_native(&mut self, start: &Start<'_>) -> Result<Failures> {
        let new_3ds = self.model.new_3ds;
        let options = start.config.options;
        // Homebrew can start in the safe mode then, so it needs more patches.
        let has_extension = new_3ds && options.contains(Options::SAFE_FIRM_ROSALINA);
        let mut failures = Failures::default();

        self.decrypt_arm9(2, NEW_3DS_ENTRY)?;
        let kernel_address = image::header(self.memory.firm).sections[2].address;
        let section = image::section(self.memory.firm, 2);
        let (kernel, Process9 { code, .. }) = find_process9(section, None)?;

        let process9 = &mut section[code];
        if new_3ds {
            failures.add(patch_firm_writes(process9));
            failures.add(patch_signature_checks(process9));
        } else {
            failures.add(patch_old_firm_writes(process9));
            failures.add(patch_old_signature_checks(process9));
        }
        if has_extension {
            failures.add(patch_access_checks(process9));
        }

        let kernel = &mut section[kernel];
        failures.add(patch_exception_handlers(kernel));
        failures.add_supervisor_break(patch_supervisor_break(kernel, kernel_address));
        if has_extension {
            failures.add(patch_panic(kernel));
            self.install_extension(start, false, &mut failures)?;
            let firmware = Firmware {
                kind: FirmwareType::Native,
                version: FirmVersion(0x45),
                prototype: None,
            };
            let options = options.difference(Options::EXTERNAL_FIRMWARE_AND_MODULES);
            self.merge_modules(&firmware, options)?;
            image::drop_first_section(self.memory.firm);
        }
        Ok(failures)
    }
}
