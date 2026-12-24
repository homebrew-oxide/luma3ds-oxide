// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH

use bytemuck::{Pod, Zeroable};

/// Color filter of one screen.
///
/// Gamma and contrast are fixed-point numbers for red, green and blue. [`Self::ONE`] stands for 1.
#[doc(alias = "ScreenFiltersCfgData")]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Pod, Zeroable)]
#[repr(C)]
pub struct ScreenFilter {
    /// Color temperature in kelvin. 6500 changes nothing.
    #[doc(alias = "cct")]
    pub temperature: u16,
    /// Not zero to invert the colors.
    pub invert: u8,
    #[doc(hidden)]
    pub _padding: [u8; 5],
    #[doc(alias = "gammaEnc")]
    pub gamma: [i64; 3],
    #[doc(alias = "contrastEnc")]
    pub contrast: [i64; 3],
}

const _: () = {
    use core::mem::offset_of;
    assert!(size_of::<ScreenFilter>() == 0x38);
    assert!(offset_of!(ScreenFilter, invert) == 2);
    assert!(offset_of!(ScreenFilter, gamma) == 8);
    assert!(offset_of!(ScreenFilter, contrast) == 0x20);
};

impl ScreenFilter {
    #[doc(alias = "FLOAT_CONV_MULT")]
    pub const ONE: i64 = 100_000_000;
    /// Decimal digits of the fixed-point numbers.
    #[doc(alias = "FLOAT_CONV_PRECISION")]
    pub const DIGITS: u32 = 8;
}

impl Default for ScreenFilter {
    /// A filter that changes nothing.
    fn default() -> Self {
        Self {
            temperature: 6500,
            invert: 0,
            _padding: [0; 5],
            gamma: [Self::ONE; 3],
            contrast: [Self::ONE; 3],
        }
    }
}
