// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2020 Aurora Wright, TuxSH
//! Why no firmware starts.

use core::fmt;

use luma_arm9_hw::power::PowerOff;
use luma_boot::InvalidLoader;

#[derive(Clone, Copy)]
pub enum Failure {
    /// Turn off without a message.
    PowerOff,
    /// The MCU has a firmware older than what any console left the factory with.
    OldMcu {
        major: u8,
        minor: u8,
    },
    Message(&'static str),
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::PowerOff => Ok(()),
            Self::OldMcu { major, minor } => {
                write!(f, "Unsupported MCU FW version {major}.{minor}.")
            }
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
