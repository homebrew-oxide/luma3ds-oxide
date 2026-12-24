// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! Computes the colors that a screen shows for the 256 values of each channel.

use super::white_point::white_point;
use super::{Curve, Filter, MAX_CONTRAST, srgb};

const VALUES: usize = 256;

/// The base 2 logarithms of all primes below 256.
#[doc(alias = "screenFilterLog2PrimesPadded")]
#[rustfmt::skip]
const LOG2_OF_PRIMES: [f32; 54] = [
    1.0, 1.584_962_5, 2.321_928, 2.807_355, 3.459_431_6, 3.700_439_7,
    4.087_463, 4.247_927_7, 4.523_562, 4.857_981, 4.954_196_5, 5.209_453_6,
    5.357_552, 5.426_265, 5.554_589, 5.727_920_5, 5.882_643, 5.930_737_5,
    6.066_089, 6.149_747, 6.189_824_6, 6.303_780_6, 6.375_039_6, 6.475_733_3,
    6.599_912_6, 6.658_211_7, 6.686_500_5, 6.741_467, 6.768_184, 6.820_179,
    6.988_684_7, 7.033_423, 7.098_032, 7.118_941_3, 7.219_168_7, 7.238_404_8,
    7.294_620_5, 7.348_728, 7.383_704, 7.434_628, 7.483_815_7, 7.499_846,
    7.577_429, 7.592_457, 7.622_051_7, 7.636_625, 7.721_099_4, 7.800_9,
    7.826_548_6, 7.839_204, 7.864_186_3, 7.900_867, 7.912_889_5, 7.971_544,
];

/// Smallest prime factor of each number, and the number divided by it.
#[doc(alias = "screenFilterOddComposites")]
const FACTORS: [(u8, u8); VALUES] = {
    let mut factors = [(1, 1); VALUES];
    let mut number = 2;
    while number < VALUES {
        let mut factor = 2;
        while !number.is_multiple_of(factor) {
            factor += 1;
        }
        factors[number] = (factor as u8, (number / factor) as u8);
        number += 1;
    }
    factors
};

/// Adding this to a number smaller than 2^22 leaves no room for a fraction, so the sum is rounded.
/// Its lowest bits are the integer.
#[doc(alias = "SCREEN_FILTER_ROUND_MAGIC")]
const ROUND: f32 = 12_582_912.0;

/// 2^x with a polynomial for the fraction of x. The integer goes to the exponent.
#[doc(alias = "ScreenFiltersMenu_FastExp2Vector")]
fn exp2(x: f32) -> f32 {
    const COEFFICIENTS: [f32; 5] = [
        0.009_675_541,
        0.055_507_13,
        0.240_221_2,
        0.693_146_94,
        1.000_000_1,
    ];
    let rounded = x + ROUND;
    let fraction = x - (rounded - ROUND);
    let power = COEFFICIENTS
        .iter()
        .fold(0.001_327_647_2, |sum, &coefficient| {
            coefficient + sum * fraction
        });
    f32::from_bits(power.to_bits().wrapping_add(rounded.to_bits() << 23))
}

/// The colors of a screen, and room to compute them. Too large for the stack of some threads.
pub(super) struct Colors {
    powers: [f32; VALUES],
    /// Red in the lowest byte, then green and blue.
    colors: [u32; VALUES],
}

impl Colors {
    pub const fn new() -> Self {
        Self {
            powers: [0.0; VALUES],
            colors: [0; VALUES],
        }
    }

    /// The color for each value is (contrast * white * value)^gamma, with all of them from 0 to 1.
    #[doc(alias = "ScreenFiltersMenu_ApplyColorSettings")]
    pub fn compute(&mut self, filter: &Filter) -> &[u32; VALUES] {
        let white = white_point(filter.temperature);
        self.colors.fill(0);
        for (channel, white) in white.into_iter().enumerate() {
            let gamma = filter.gamma[channel];
            self.set_powers(gamma);
            let base = filter.contrast[channel].clamp(0.0, MAX_CONTRAST) * white;
            // Without contrast the screen is black, also when the gamma is zero.
            let scale = if base > 0.0 {
                255.0 * libm::powf(base, gamma) / self.powers[VALUES - 1]
            } else {
                0.0
            };
            for (color, power) in self.colors.iter_mut().zip(self.powers) {
                let value = (ROUND + power * scale).to_bits() as i32 - ROUND.to_bits() as i32;
                *color |= (value.clamp(0, 0xFF) as u32) << (8 * channel);
            }
        }

        let table = match filter.curve {
            Curve::Unchanged => None,
            Curve::Top => Some(&srgb::TOP),
            Curve::Bottom => Some(&srgb::BOTTOM),
        };
        let inverted = if filter.is_inverted { 0xFF_FFFF } else { 0 };
        for color in &mut self.colors {
            if let Some(table) = table {
                let [red, green, blue, _] = color.to_le_bytes().map(usize::from);
                let [red, green, blue] = [table[red][0], table[green][1], table[blue][2]];
                *color = u32::from_le_bytes([red, green, blue, 0]);
            }
            *color ^= inverted;
        }
        &self.colors
    }

    /// Only the powers of primes need more than a multiplication.
    #[doc(alias = "ScreenFiltersMenu_BuildGammaTable")]
    fn set_powers(&mut self, exponent: f32) {
        self.powers[0] = 0.0;
        self.powers[1] = 1.0;
        let mut logarithms = LOG2_OF_PRIMES.iter();
        for number in 2..VALUES {
            let (factor, rest) = FACTORS[number];
            self.powers[number] = if rest == 1 {
                // There is one for each prime.
                logarithms.next().map_or(0.0, |log| exp2(log * exponent))
            } else {
                self.powers[usize::from(factor)] * self.powers[usize::from(rest)]
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::filters::MAX_GAMMA;

    /// Hashes of the colors for 20 groups of 100 random filters.
    fn hashes(mut filter: impl FnMut(&mut dyn FnMut(u16) -> u16) -> Filter) -> [u32; 20] {
        let mut state = 1u32;
        let mut next = |count| {
            state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (state >> 16) as u16 % count
        };
        let mut colors = Colors::new();
        [(); 20].map(|()| {
            (0..100).fold(0x811C_9DC5, |hash, _| {
                let colors = colors.compute(&filter(&mut next));
                colors.iter().fold(hash, |hash: u32, color| {
                    (hash ^ color).wrapping_mul(0x0100_0193)
                })
            })
        })
    }

    fn filter(
        next: &mut dyn FnMut(u16) -> u16,
        temperature: u16,
        mut gamma: impl FnMut(&mut dyn FnMut(u16) -> u16) -> f32,
        mut contrast: impl FnMut(&mut dyn FnMut(u16) -> u16) -> f32,
    ) -> Filter {
        let mut filter = Filter {
            temperature,
            is_inverted: next(2) != 0,
            curve: [Curve::Unchanged, Curve::Top, Curve::Bottom][usize::from(next(3))],
            ..Filter::DEFAULT
        };
        for channel in 0..3 {
            filter.gamma[channel] = gamma(next);
            filter.contrast[channel] = contrast(next);
        }
        filter
    }

    /// The expected values come from the C code on the console, with the same filters.
    #[test]
    fn colors_match_the_original() {
        let from_menu = hashes(|next| {
            let temperature = 1000 + 100 * next(242);
            let step = |value| f32::from(value) * 0.01;
            filter(
                next,
                temperature,
                |next| step(next(401)),
                |next| step(next(801)),
            )
        });
        assert_eq!(
            from_menu,
            [
                0xE90D_93C3,
                0x2606_2B99,
                0x566E_64A0,
                0xA157_0943,
                0x704E_1AC4,
                0xC37B_0434,
                0xFA4A_0415,
                0xD3C2_203E,
                0x92EA_F722,
                0xC5D9_77C1,
                0xCFE6_2E44,
                0x3854_2A33,
                0xE4F8_EF6B,
                0xFDD6_B0E3,
                0x1291_1F80,
                0xB99F_6A74,
                0x4FBD_EC17,
                0xAA6E_32F6,
                0xEB2D_9F36,
                0x4D5E_4C7F,
            ]
        );
        let from_file = hashes(|next| {
            let temperature = 1000 + next(24100);
            let part = |value| f32::from(value) / 32768.0;
            filter(
                next,
                temperature,
                |next| part(next(32768)) * MAX_GAMMA,
                |next| part(next(32768)) * MAX_CONTRAST,
            )
        });
        assert_eq!(
            from_file,
            [
                0x9A22_91A1,
                0x401E_20EB,
                0x2E37_319A,
                0xC967_C48F,
                0x7A23_4BFC,
                0x3278_2540,
                0xB492_4E22,
                0x59BA_E790,
                0x4419_E6E8,
                0x4B3B_7C50,
                0x9247_0BA7,
                0x5210_44E9,
                0x74DB_8989,
                0xA50C_5FEB,
                0x487B_ED03,
                0xBA7A_BD25,
                0x5AAE_83C6,
                0x46B3_3D0E,
                0x7471_309A,
                0x2989_8B3F,
            ]
        );
    }
}
