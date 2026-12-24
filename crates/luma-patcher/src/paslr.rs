// SPDX-License-Identifier: MIT
// Copyright (c) 2016 Yifan Lu
// Copyright (c) 2016-2020 AuroraWright, TuxSH
//! Partial address space layout randomization: a program gets its memory in pieces, whose order
//! in physical memory is random. Only the build for work on exploits uses it.

use core::ops::Range;

use ctru_services::exheader::{Info, ResourceLimitCategory};

use crate::{PAGE_SIZE, memory_region};

const REGION_APPLICATION: u32 = 0x100;
const REGION_SYSTEM: u32 = 0x200;
/// Kernel version of system version 11.2.
const KERNEL_2_57: u16 = 2 << 8 | 57;

/// Unique IDs of games with known exploits, and of the eShop.
#[rustfmt::skip]
const TITLES: [u32; 33] = [
    0x0209, 0x0219, 0x0229, 0x0269, 0x0289, // Nintendo eShop
    0x0334, 0x0335, 0x0336,                 // The Legend of Zelda: Ocarina of Time 3D
    0x0343, 0x0465, 0x04B3,                 // Cubic Ninja
    0x0913, 0x09FA, 0x0933,                 // Freakyforms Deluxe
    0x07FD, 0x0961,                         // VVVVVV
    0x0A5D, 0x0A5E, 0x0A6F, 0x0C61, 0x0C81, // Paper Mario: Sticker Star
    0x0D7C, 0x0D7D, 0x0D7E,                 // Steel Diver: Sub Wars
    0x11C4,                                 // Pokemon Omega Ruby
    0x11C5,                                 // Pokemon Alpha Sapphire
    0x149B, 0x1746, 0x1744,                 // Pokemon Super Mystery Dungeon
    0x1773, 0x12C1, 0x136E,                 // Citizens of Earth
    0x17C1,                                 // Pokemon Picross
];

/// Whether a program gets its memory in random order.
#[doc(alias = "needsPaslr")]
pub fn applies_to(program: &Info) -> bool {
    let caps = &program.aci.local_caps;
    match memory_region(program) {
        Some(REGION_APPLICATION) => {}
        Some(REGION_SYSTEM) if caps.reslimit_category != ResourceLimitCategory::LIB_APPLET => {}
        _ => return false,
    }
    let descriptors = &program.aci.kernel_caps.descriptors;
    let kernel = descriptors.iter().rfind(|&&word| word >> 25 == 0x7E);
    if kernel.is_some_and(|&word| word as u16 >= KERNEL_2_57) {
        return true;
    }
    // Only titles of the 3DS have such an ID.
    let unique_id = (caps.title_id >> 8 & 0xF_FFFF) as u32;
    caps.title_id >> 46 == 0x10 && TITLES.contains(&unique_id)
}

/// The random numbers of the official loader.
#[doc(alias = "getRandomInt")]
#[derive(Clone, Debug, Default)]
pub struct Random(u64);

impl Random {
    pub const fn new() -> Self {
        Self(0)
    }

    /// A number below `limit`. `tick` is the current system tick.
    pub const fn next(&mut self, tick: u64, limit: u32) -> u32 {
        let mixed = (self.0 >> 7).wrapping_sub((tick as i64 >> 2) as u64);
        self.0 = (mixed ^ self.0) & 0x49CC_9BA7_FC61_CA67;
        let value = self
            .0
            .wrapping_mul(0x5D58_8B65_6C07_8965)
            .wrapping_add(0x2_9EC3);
        (((value >> 32) * limit as u64) >> 32) as u32
    }
}

/// Divides `size` bytes of address space into pieces, and returns them in the order in which they
/// have to be allocated. `random` returns a number below its argument.
///
/// The first seven have a random size of up to 15 times 64 KiB, which is a large page for the MMU.
/// An eighth one gets the rest.
pub fn pieces(
    size: u32,
    mut random: impl FnMut(u32) -> u32,
) -> impl Iterator<Item = Range<u32>> + Clone {
    const LARGE_PAGE: u32 = 16 * PAGE_SIZE;

    let size = size & !(PAGE_SIZE - 1);
    let mut pieces = [const { 0..0 }; 8];
    let mut count = 0;
    let mut start = 0;
    while count < 7 {
        let units = ((size - start) / LARGE_PAGE).min(15);
        if units == 0 {
            break;
        }
        let end = start + LARGE_PAGE * (1 + random(units));
        pieces[count] = start..end;
        start = end;
        count += 1;
    }
    if start < size {
        pieces[count] = start..size;
        count += 1;
    }

    // Pages that do not fill a large page stay at the end.
    let shuffled = count - usize::from(!size.is_multiple_of(LARGE_PAGE));
    for last in (0..shuffled).rev() {
        pieces.swap(last, random(last as u32 + 1) as usize);
    }
    pieces.into_iter().take(count)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::vec::Vec;

    fn program(title: u64, descriptors: &[u32]) -> Info {
        let mut info: Info = bytemuck::Zeroable::zeroed();
        info.aci.local_caps.title_id = title;
        let target = &mut info.aci.kernel_caps.descriptors;
        target.fill(!0);
        target[..descriptors.len()].copy_from_slice(descriptors);
        info
    }

    #[test]
    fn programs() {
        const APPLICATION: u32 = 0xFF00_0100;
        const SYSTEM: u32 = 0xFF00_0200;
        let applies = |title, descriptors: &[u32]| applies_to(&program(title, descriptors));

        assert!(applies(0x0004_0000_0003_3500, &[APPLICATION]));
        assert!(!applies(0x0004_0000_0003_3600 + 0x100, &[APPLICATION]));
        assert!(!applies(0x0004_0000_0003_3500, &[0xFF00_0300]));
        assert!(!applies(0x0004_8000_0003_3500, &[APPLICATION]));
        assert!(applies(1, &[APPLICATION, 0xFC00_0239]));
        assert!(!applies(1, &[APPLICATION, 0xFC00_0238]));
        assert!(applies(1, &[SYSTEM, 0xFC00_0239]));

        let mut applet = program(1, &[SYSTEM, 0xFC00_0239]);
        applet.aci.local_caps.reslimit_category = ResourceLimitCategory::LIB_APPLET;
        assert!(!applies_to(&applet));
    }

    #[test]
    fn pieces_cover_everything_once() {
        let mut state = Random::new();
        for size in [
            0, 0xFFF, 0x1000, 0xF000, 0x1_0000, 0x1_1000, 0x12_3000, 0x200_5000,
        ] {
            let order: Vec<_> =
                pieces(size, |limit| state.next(u64::from(size) << 7, limit)).collect();
            if !size.is_multiple_of(0x1_0000) && size >= 0x1000 {
                assert_eq!(order.last().unwrap().end, size);
            }
            let mut sorted = order;
            sorted.sort_by_key(|piece| piece.start);
            let mut end = 0;
            for piece in sorted {
                assert_eq!(piece.start, end);
                assert!(piece.end > piece.start);
                end = piece.end;
            }
            assert_eq!(end, size & !0xFFF);
        }
    }
}
