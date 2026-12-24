// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2020 Aurora Wright, TuxSH
//! Caches of the ARM9.
//!
//! Write back the data cache and drop the instruction cache before the ARM11 or a DMA unit reads
//! memory, before new code runs, and before the console restarts or turns off.
//!
//! All functions are inlined, so that code in the ITCM can use them after the rest of the program
//! is gone. Other computers keep their caches coherent, so there the functions do nothing.

use core::ops::Range;

const LINE: usize = 32;

/// First addresses of all cache lines that `range` touches.
#[inline(always)]
fn lines(range: Range<*const u8>) -> impl Iterator<Item = usize> {
    (range.start.addr() & !(LINE - 1)..range.end.addr()).step_by(LINE)
}

/// Waits until all writes have reached the memory.
#[inline(always)]
pub fn drain_write_buffer() {
    // SAFETY: only waits.
    #[cfg(target_arch = "arm")]
    unsafe {
        core::arch::asm!("mcr p15, 0, {}, c7, c10, 4", in(reg) 0, options(nostack, preserves_flags));
    }
}

/// Writes back and drops the whole data cache.
#[doc(alias = "flushEntireDCache")]
#[inline(always)]
pub fn flush_data() {
    // Four sets with 32 lines each.
    #[cfg(target_arch = "arm")]
    for line in (0..4u32).flat_map(|set| (0..32).map(move |index| set << 30 | index << 5)) {
        // SAFETY: the memory has the same content afterwards.
        unsafe {
            core::arch::asm!("mcr p15, 0, {}, c7, c14, 2", in(reg) line, options(nostack, preserves_flags));
        }
    }
    drain_write_buffer();
}

/// Writes back and drops the lines of a range from the data cache.
#[doc(alias = "flushDCacheRange")]
#[inline(always)]
pub fn flush_data_range(range: Range<*const u8>) {
    for _line in lines(range) {
        // SAFETY: the memory has the same content afterwards.
        #[cfg(target_arch = "arm")]
        unsafe {
            core::arch::asm!("mcr p15, 0, {}, c7, c14, 1", in(reg) _line, options(nostack, preserves_flags));
        }
    }
    drain_write_buffer();
}

/// Drops the whole instruction cache.
#[doc(alias = "flushEntireICache")]
#[inline(always)]
pub fn invalidate_instructions() {
    // SAFETY: the processor reads the instructions again.
    #[cfg(target_arch = "arm")]
    unsafe {
        core::arch::asm!("mcr p15, 0, {}, c7, c5, 0", in(reg) 0, options(nostack, preserves_flags));
    }
}

/// Drops the lines of a range from the instruction cache.
#[doc(alias = "flushICacheRange")]
#[inline(always)]
pub fn invalidate_instruction_range(range: Range<*const u8>) {
    for _line in lines(range) {
        // SAFETY: the processor reads the instructions again.
        #[cfg(target_arch = "arm")]
        unsafe {
            core::arch::asm!("mcr p15, 0, {}, c7, c5, 1", in(reg) _line, options(nostack, preserves_flags));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::ptr::without_provenance;

    #[test]
    fn covers_every_touched_line() {
        let lines = |range: Range<usize>| {
            lines(without_provenance(range.start)..without_provenance(range.end))
        };
        assert!(lines(0x1010..0x1041).eq([0x1000, 0x1020, 0x1040]));
        assert!(lines(0x1000..0x1020).eq([0x1000]));
        assert_eq!(lines(0x1000..0x1000).count(), 0);
    }
}
