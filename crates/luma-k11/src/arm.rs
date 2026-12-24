// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2020 Aurora Wright, TuxSH
//! Branch instructions of ARM code.

/// Instruction at `from` that jumps to `to`.
#[doc(alias = "makeArmBranch")]
pub const fn branch(from: u32, to: u32) -> u32 {
    let offset = to.wrapping_sub(from.wrapping_add(8));
    0xEA00_0000 | offset >> 2 & 0xFF_FFFF
}

/// Where `instruction` at `address` jumps to.
#[doc(alias = "decodeArmBranch")]
pub const fn branch_target(address: u32, instruction: u32) -> u32 {
    let offset = (instruction << 8) as i32 >> 6;
    address.wrapping_add(8).wrapping_add_signed(offset)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn branches_convert_both_ways() {
        assert_eq!(branch(0xFFFF_0010, 0xFFFF_0018), 0xEA00_0000);
        assert_eq!(branch(0x100, 0x100), 0xEAFF_FFFE);
        assert_eq!(branch_target(0x100, 0xEBFF_FFFE), 0x100);
        for (from, to) in [(0xDFF8_1000, 0xDFF9_0000), (0xFFF0_8004, 0xFFF0_0000)] {
            assert_eq!(branch_target(from, branch(from, to)), to);
        }
    }
}
