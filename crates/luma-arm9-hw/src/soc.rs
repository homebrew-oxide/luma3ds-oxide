// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! Registers that tell which console this is and how it started.

use luma_mmio::Reg;

// SAFETY: registers of the ARM9 whose values have no effect on memory.
const BOOTENV: Reg<u32> = unsafe { Reg::new(0x1001_0000) };
// SAFETY: see above.
const UNITINFO: Reg<u8> = unsafe { Reg::new(0x1001_0010) };
// SAFETY: see above.
const TWL_UNITINFO: Reg<u8> = unsafe { Reg::new(0x1001_0014) };
// SAFETY: see above.
const OTP_DEVICE_CONSOLE_ID: Reg<u64> = unsafe { Reg::new(0x1001_2000) };
// SAFETY: see above.
const OTP_TWL_CONSOLE_ID: Reg<u64> = unsafe { Reg::new(0x1001_2100) };
// SAFETY: see above.
const SOC_INFO: Reg<u32> = unsafe { Reg::new(0x1014_0FFC) };

/// How the last start of the console went. Zero after it was off.
#[doc(alias = "CFG_BOOTENV")]
pub fn boot_environment() -> u32 {
    BOOTENV.read()
}

#[doc(alias = "CFG_BOOTENV")]
pub fn set_boot_environment(value: u32) {
    BOOTENV.write(value);
}

#[doc(alias = "ISN3DS")]
#[inline(always)]
pub fn is_new_3ds() -> bool {
    SOC_INFO.read() & 2 != 0
}

/// Whether this is a console for developers.
#[doc(alias("ISDEVUNIT", "CFG_UNITINFO"))]
#[inline(always)]
pub fn is_developer_unit() -> bool {
    UNITINFO.read() != 0
}

/// What decides about keys, addresses and patches.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Model {
    pub new_3ds: bool,
    /// See [`is_developer_unit`].
    pub developer: bool,
}

impl Model {
    /// The console that runs this code.
    pub fn detect() -> Self {
        Self {
            new_3ds: is_new_3ds(),
            developer: is_developer_unit(),
        }
    }
}

/// Value of [`is_developer_unit`] that a DSi or GBA firmware sees.
#[doc(alias = "CFG_TWLUNITINFO")]
pub fn set_twl_developer_unit(value: u8) {
    TWL_UNITINFO.write(value);
}

/// Number of a console for developers that DSi titles see.
#[doc(alias = "OTP_DEVCONSOLEID")]
pub fn device_console_id() -> u64 {
    OTP_DEVICE_CONSOLE_ID.read()
}

#[doc(alias = "OTP_TWLCONSOLEID")]
pub fn set_twl_console_id(value: u64) {
    OTP_TWL_CONSOLE_ID.write(value);
}
