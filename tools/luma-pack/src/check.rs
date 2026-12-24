// SPDX-License-Identifier: GPL-3.0-or-later
//! What the linker does not notice.

use std::collections::BTreeSet;
use std::ops::RangeInclusive;

use object::read::elf::ElfFile32;
use object::{Object, ObjectSection, ObjectSegment, ObjectSymbol, RelocationTarget};

use crate::Result;

/// The part of the ITCM that belongs to the first stage, with its end, where the stack starts.
const ITCM: RangeInclusive<u64> = 0x01FF_8000..=0x01FF_B800;

/// A section of a FIRM is one block, and segments behind a gap would be missing in it.
pub fn segments(file: &[u8]) -> Result<()> {
    let elf = ElfFile32::<object::Endianness>::parse(file)?;
    let size: u64 = elf
        .segments()
        .filter(|segment| segment.file_range().1 != 0)
        .map(|segment| segment.size())
        .sum();
    let program = firmtool::load_elf(file)?;
    if size != program.data.len() as u64 {
        return Err(format!("gap between the segments of {:#010x}", program.address).into());
    }
    Ok(())
}

/// The code in the ITCM runs when the rest of the first stage is gone, so it must not refer to
/// anything outside.
pub fn itcm(file: &[u8]) -> Result<()> {
    let elf = ElfFile32::<object::Endianness>::parse(file)?;
    let mut relocations = elf
        .section_by_name(".itcm_loadable")
        .ok_or("the first stage has no code for the ITCM")?
        .relocations()
        .peekable();
    if relocations.peek().is_none() {
        return Err("the first stage is linked without --emit-relocs".into());
    }
    let mut outside = BTreeSet::new();
    for (address, relocation) in relocations {
        let RelocationTarget::Symbol(index) = relocation.target() else {
            continue;
        };
        let symbol = elf.symbol_by_index(index)?;
        if !ITCM.contains(&symbol.address()) {
            let name = match symbol.section_index() {
                Some(section) if symbol.name()?.is_empty() => {
                    elf.section_by_index(section)?.name()?
                }
                _ => symbol.name()?,
            };
            outside.insert(format!("\n  {address:#010x} needs {name}"));
        }
    }
    if !outside.is_empty() {
        let list: String = outside.into_iter().collect();
        return Err(format!("code in the ITCM refers to something outside:{list}").into());
    }
    Ok(())
}
