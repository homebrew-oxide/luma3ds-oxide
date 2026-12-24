// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH

use core::fmt;

use luma_crypto::{Arm9SectionError, MissingKey};

/// Why the firmware cannot start. The texts are for the error screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The file is too small to be firmware.
    InvalidExternalFirm,
    /// There is no ticket for the encrypted file.
    Cetk,
    DecryptExternalFirm,
    CorruptedExternalFirm,
    /// Neither the CTRNAND nor a file has the firmware.
    NoFirm,
    /// The firmware is for the other model.
    WrongConsole {
        external: bool,
    },
    /// Firmware 1.x and 2.x only starts from the SysNAND.
    OldEmuNand,
    /// Firmware 1.x and 2.x has no safe mode.
    OldSafeMode,
    Arm9Section(Arm9SectionError),
    MissingKey(MissingKey),
    /// The section of the ARM9 has no Process9.
    Process9,
    Kernel11,
    ModulesTooLarge,
    /// A module of the firmware or of our own has another layout than all known ones.
    ModuleLayout,
    /// A module from a file is damaged or has the wrong name.
    InvalidExternalModule,
    /// The kernel does not take our system modules.
    PatchModuleLoading,
    /// No copy of the boot ROM for the prototype. The number is that of the console.
    NoBootRom {
        device_id: u32,
    },
    /// So many patches did not fit.
    FailedPatches(u32),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match *self {
            Self::InvalidExternalFirm => "The external FIRM is not valid.",
            Self::Cetk => "The cetk is missing or corrupted.",
            Self::DecryptExternalFirm => "Unable to decrypt the external FIRM.",
            Self::CorruptedExternalFirm => "The external FIRM is invalid or corrupted.",
            Self::NoFirm => {
                "Unable to mount CTRNAND or load the CTRNAND FIRM.\nPlease use an external one."
            }
            Self::WrongConsole { external } => {
                let place = if external { "external" } else { "CTRNAND" };
                return write!(f, "The {place} FIRM is not for this console.");
            }
            Self::OldEmuNand => {
                "An old unsupported EmuNAND has been detected.\nLuma3DS is unable to boot it."
            }
            Self::OldSafeMode => "SAFE_MODE is not supported on 1.x/2.x FIRM.",
            Self::Arm9Section(error) => return error.fmt(f),
            Self::MissingKey(error) => return error.fmt(f),
            Self::Process9 => "Failed to get Process9 data.",
            Self::Kernel11 => "Failed to get Kernel11 data.",
            Self::ModulesTooLarge => "The external FIRM modules are too large.",
            Self::ModuleLayout => "One of the external FIRM modules have invalid layout.",
            Self::InvalidExternalModule => "An external FIRM module is invalid or corrupted.",
            Self::PatchModuleLoading => "Failed to load sysmodules",
            Self::NoBootRom { device_id } => {
                return write!(
                    f,
                    "No valid boot9 backup was found in memory or in\n\
                     luma/backups/{device_id:08X}/boot9.bin. Please make\n\
                     sure you have a valid backup to use this FIRM."
                );
            }
            Self::FailedPatches(count) => {
                return write!(f, "Failed to apply {count} FIRM patch(es).");
            }
        })
    }
}

impl core::error::Error for Error {}

impl From<Arm9SectionError> for Error {
    fn from(error: Arm9SectionError) -> Self {
        Self::Arm9Section(error)
    }
}

impl From<MissingKey> for Error {
    fn from(error: MissingKey) -> Self {
        Self::MissingKey(error)
    }
}
