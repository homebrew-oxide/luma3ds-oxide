// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2020 Aurora Wright, TuxSH
//! Why nothing starts.

use core::fmt;

use luma_arm9_hw::power::PowerOff;
use luma_boot::{InvalidLoader, MountPoint};
use luma_crypto::MissingKey;

#[derive(Clone, Copy)]
pub enum Failure {
    /// Turn off without a message.
    PowerOff,
    /// The MCU has a firmware older than what any console left the factory with.
    OldMcu {
        major: u8,
        minor: u8,
    },
    /// `boot.firm` is not on a drive that we know.
    UnsupportedLocation(MountPoint),
    Firm(luma_firm::Error),
    Message(&'static str),
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::PowerOff => Ok(()),
            Self::OldMcu { major, minor } => {
                write!(f, "Unsupported MCU FW version {major}.{minor}.")
            }
            Self::UnsupportedLocation(drive) => {
                write!(f, "Launched from an unsupported location: {drive}.")
            }
            Self::Firm(error) => error.fmt(f),
            Self::Message(message) => f.write_str(message),
        }
    }
}

impl From<PowerOff> for Failure {
    fn from(_: PowerOff) -> Self {
        Self::PowerOff
    }
}

impl From<InvalidLoader> for Failure {
    fn from(_: InvalidLoader) -> Self {
        Self::Message("Launched using an unsupported loader.")
    }
}

impl From<MissingKey> for Failure {
    fn from(error: MissingKey) -> Self {
        Self::Firm(error.into())
    }
}

impl From<luma_menu9::Error> for Failure {
    fn from(error: luma_menu9::Error) -> Self {
        error.message().map_or(Self::PowerOff, Self::Message)
    }
}

impl From<luma_firm::Error> for Failure {
    fn from(error: luma_firm::Error) -> Self {
        Self::Firm(error)
    }
}
