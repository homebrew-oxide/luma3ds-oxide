// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! Result codes of the supervisor calls. Programs compare them, so they never change.

/// Zero, a positive value with a meaning of its own, or an error with the highest bit set.
#[doc(alias = "Result")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(transparent)]
pub struct ResultCode(pub u32);

impl ResultCode {
    pub const SUCCESS: Self = Self(0);
    pub const INVALID_HANDLE: Self = Self(0xD8E0_07F7);
    /// Unknown type of `GetProcessInfo`.
    pub const INVALID_ENUM_VALUE: Self = Self(0xD8E0_07ED);
    /// Unknown type or parameter of the other calls.
    pub const NOT_IMPLEMENTED: Self = Self(0xF8C0_07F4);
    pub const INVALID_ADDRESS: Self = Self(0xE0E0_1BF5);
    pub const INVALID_NAME_ADDRESS: Self = Self(0xD900_1814);
    pub const NAME_TOO_LONG: Self = Self(0xE0E0_181E);
    /// No session with the service exists yet.
    pub const TIMEOUT: Self = Self(0x0940_1BFE);
    pub const OUT_OF_MEMORY: Self = Self(0xD860_07F3);
    pub const INVALID_OPERATION: Self = Self(0xE0E0_1BEE);
    pub const TOO_MANY_LOCALES: Self = Self(0xD860_9013);
    pub const TOO_MANY_SYSCALL_FILTERS: Self = Self(0xC860_18FF);
    pub const NO_SYSCALL_FILTER: Self = Self(0xE0E0_1BFD);

    pub const fn is_error(self) -> bool {
        self.0 >> 31 != 0
    }

    /// Separates errors from everything else.
    pub const fn check(self) -> Result<u32, Self> {
        if self.is_error() {
            Err(self)
        } else {
            Ok(self.0)
        }
    }
}

impl From<Result<(), Self>> for ResultCode {
    fn from(result: Result<(), Self>) -> Self {
        result.err().unwrap_or(Self::SUCCESS)
    }
}
