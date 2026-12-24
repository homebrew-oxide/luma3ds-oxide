// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! A FIRM in memory.

use core::mem::offset_of;
use core::ops::Range;

use luma_crypto::{Registers, Sha};
use luma_headers::{Firm, FirmSection};

use crate::FIRM_ADDRESS;
use crate::memory::{AXI_WRAM, VRAM};

/// Memory that sections may go to.
const TARGETS: [Range<u32>; 4] = [
    0x0800_0000..0x0810_0000,
    VRAM,
    // The rest is for the exception vectors of the ARM11.
    AXI_WRAM.start..0x1FFF_FC00,
    0x2000_0000..0x2800_0000,
];

/// The FIRM at the start of `memory`.
pub fn header(memory: &[u8]) -> Firm {
    bytemuck::pod_read_unaligned(&memory[..size_of::<Firm>()])
}

/// Where the data of a section is. Empty if that is outside of the memory.
pub fn section_range(memory: &[u8], index: usize) -> Range<usize> {
    let FirmSection { offset, size, .. } = header(memory).sections[index];
    let start = (offset as usize).min(memory.len());
    start..start.saturating_add(size as usize).min(memory.len())
}

pub fn section(memory: &mut [u8], index: usize) -> &mut [u8] {
    let range = section_range(memory, index);
    &mut memory[range]
}

pub fn set_arm9_entry(memory: &mut [u8], address: u32) {
    let offset = offset_of!(Firm, arm9_entry);
    memory[offset..offset + 4].copy_from_slice(&address.to_le_bytes());
}

/// Keeps the chainloader from copying the first section, because it is in place already.
pub fn drop_first_section(memory: &mut [u8]) {
    let offset = offset_of!(Firm, sections) + offset_of!(FirmSection, size);
    memory[offset..offset + 4].fill(0);
}

fn entry_is_in(entry: u32, section: &FirmSection) -> bool {
    (section.address..section.address.wrapping_add(section.size)).contains(&entry)
}

/// Whether a file of `size` bytes is a FIRM that can start.
#[doc(alias = "checkFirm")]
pub fn is_valid(memory: &[u8], sha: &mut Sha<impl Registers>, size: u32) -> bool {
    let firm = header(memory);
    // Without an entry point for the ARM11, only the ARM9 starts.
    if firm.magic != Firm::MAGIC || firm.arm9_entry == 0 {
        return false;
    }
    let sizes = firm.sections.iter().map(|section| section.size);
    let used = sizes.fold(Firm::HEADER_SIZE, u32::wrapping_add);
    if size < used {
        return false;
    }
    let firm_end = FIRM_ADDRESS.wrapping_add(used);

    let data_of = |section: &FirmSection| {
        let data = memory.get(section.offset as usize..)?;
        data.get(..section.size as usize)
    };

    let sections = || firm.sections.iter().filter(|section| section.size != 0);
    let mut is_valid = |section: &FirmSection| {
        let FirmSection {
            offset,
            address,
            size,
            hash,
            ..
        } = *section;
        let Some(end) = address.checked_add(size) else {
            return false;
        };
        offset >= Firm::HEADER_SIZE
            && address & 3 == 0
            && offset & 0x1FF == 0
            && size & 0x1FF == 0
            // Not even next to it.
            && (end < FIRM_ADDRESS || address > firm_end)
            && TARGETS.iter().any(|target| address >= target.start && end <= target.end)
            && data_of(section).is_some_and(|data| sha.sha256(data) == hash)
    };
    sections().all(&mut is_valid)
        && sections().any(|section| entry_is_in(firm.arm9_entry, section))
        && (firm.arm11_entry == 0
            || sections().any(|section| entry_is_in(firm.arm11_entry, section)))
}
