// SPDX-License-Identifier: MIT
// Copyright (c) 2016 Yifan Lu
// Copyright (c) 2016-2020 AuroraWright, TuxSH

use ctru_services::exheader::Arm11CoreInfo;

/// Memory layouts that applications start with instead of their own.
///
/// From the lowest bit on: whether this is only a question for the current value, whether the
/// modes for the Old 3DS and the New 3DS count, and three bits for each of these modes.
#[doc(alias = "ControlApplicationMemoryModeOverrideConfig")]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MemoryModeOverride(u32);

impl MemoryModeOverride {
    pub const fn new() -> Self {
        Self(0)
    }

    /// Handles a request and returns the current value.
    pub const fn request(&mut self, value: u32) -> u32 {
        if value & 1 == 0 {
            self.0 = value;
        }
        self.0
    }

    pub fn apply(self, core: &mut Arm11CoreInfo) {
        let mode = |shift: u32| (self.0 >> shift & 7) as u8;
        if self.0 & 1 << 1 != 0 {
            core.flag0 = core.flag0.with_o3ds_system_mode(mode(3));
        }
        if self.0 & 1 << 2 != 0 {
            core.flag2 = core.flag2.with_n3ds_system_mode(mode(6));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bytemuck::Zeroable;

    fn modes(value: MemoryModeOverride) -> (u8, u8) {
        let mut core = Arm11CoreInfo::zeroed();
        core.flag0 = core.flag0.with_o3ds_system_mode(1).with_affinity_mask(3);
        core.flag2 = core.flag2.with_n3ds_system_mode(2);
        value.apply(&mut core);
        assert_eq!(core.flag0.affinity_mask(), 3);
        (core.flag0.o3ds_system_mode(), core.flag2.n3ds_system_mode())
    }

    #[test]
    fn questions_change_nothing() {
        let mut value = MemoryModeOverride::new();
        assert_eq!(modes(value), (1, 2));
        assert_eq!(value.request(0b101_110_010), 0b101_110_010);
        assert_eq!(value.request(0b111), 0b101_110_010);
        assert_eq!(modes(value), (6, 2));
        assert_eq!(value.request(0b101_110_100), 0b101_110_100);
        assert_eq!(modes(value), (1, 5));
    }
}
