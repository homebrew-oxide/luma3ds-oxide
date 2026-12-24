// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! The extension for the kernel of the ARM11.

use luma_abi::kext::{BASE_ADDRESS, CfwFlags, CfwInfo, Parameters, header};
use luma_crypto::Registers;
use luma_patches::{Kernel11, PatchError};

use crate::native::Failures;
use crate::{Error, FirmwareFiles, Loader, Result, Start, image};

impl<F: FirmwareFiles, A: Registers, H: Registers> Loader<'_, F, A, H> {
    /// Makes the kernel call the extension, and tells the extension about this start.
    #[doc(alias = "installK11Extension")]
    pub(crate) fn install_extension(
        &mut self,
        start: &Start<'_>,
        initialize_sd: bool,
        failures: &mut Failures,
    ) -> Result {
        let new_3ds = self.model.new_3ds;
        let kernel = image::section(self.memory.firm, 1);
        let mut kernel = Kernel11::new(kernel).map_err(|_| Error::Kernel11)?;

        let mut flags = CfwFlags::empty();
        flags.set(CfwFlags::RELEASE, start.is_release);
        flags.set(CfwFlags::NEW_3DS, new_3ds);
        flags.set(CfwFlags::INITIALIZE_SD, initialize_sd);
        flags.set(CfwFlags::SD_MODE, start.is_sd_mode);
        let info = CfwInfo::new(start.config, start.commit_hash, flags, *start.path);

        let handlers = kernel.install_extension();
        failures.add(handlers.and_then(|handlers| {
            set_parameters(self.memory.vram, new_3ds, handlers, info).ok_or(PatchError)
        }));
        failures.add(kernel.patch(new_3ds));
        Ok(())
    }
}

/// Fills in the parameters of the extension at the start of the VRAM.
fn set_parameters(
    vram: &mut [u8],
    new_3ds: bool,
    original_handlers: [u32; 4],
    info: CfwInfo,
) -> Option<()> {
    let offset = |field: u32| {
        let word = vram.get(field as usize..)?.first_chunk()?;
        u32::from_le_bytes(*word).checked_sub(BASE_ADDRESS)
    };
    let size = offset(header::END)?;
    let parameters = offset(header::PARAMETERS)? as usize;
    let parameters = vram
        .get_mut(parameters..)?
        .get_mut(..size_of::<Parameters>())?;
    let old: Parameters = bytemuck::pod_read_unaligned(parameters);
    // End of the memory region for system modules, which the extension takes a part of.
    let end: u32 = if new_3ds { 0x2E00_0000 } else { 0x26C0_0000 };
    parameters.copy_from_slice(bytemuck::bytes_of(&Parameters {
        base_address: end.wrapping_sub(size),
        stolen_system_memory: size,
        original_handlers,
        done: 0,
        info,
        ..old
    }));
    Some(())
}
