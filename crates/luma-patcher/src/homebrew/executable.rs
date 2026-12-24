// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2020 Aurora Wright, TuxSH, fincs
//! The 3DSX format. fincs wrote the code that this comes from.
//!
//! A file has these parts: header, numbers of relocations for each segment, code, read-only data,
//! data without the zeros at its end, then the relocations of each segment.

use bytemuck::{Pod, Zeroable, bytes_of_mut, cast_slice_mut};

use super::ARGUMENTS_SIZE;
use crate::image::word;
use crate::{File, PAGE_SIZE};

const MAGIC: [u8; 4] = *b"3DSX";

#[doc(alias = "_3DSX_Header")]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
#[repr(C)]
struct Header {
    magic: [u8; 4],
    header_size: u16,
    /// Size of the numbers of relocations of one segment.
    relocation_header_size: u16,
    format_version: u32,
    flags: u32,
    /// Code, read-only data and data.
    segment_sizes: [u32; 3],
    /// Part of the data that is zero and not in the file.
    bss_size: u32,
}
const _: () = assert!(size_of::<Header>() == 32);

/// Skips some words from the last place and changes the ones after them.
#[doc(alias = "_3DSX_Reloc")]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
#[repr(C)]
struct Relocation {
    skip: u16,
    patch: u16,
}

/// Space for relocations on their way from the file.
#[doc(alias = "s_relocBuf")]
pub struct RelocationBuffer([Relocation; 512]);

impl RelocationBuffer {
    pub const fn new() -> Self {
        Self([Relocation { skip: 0, patch: 0 }; 512])
    }
}

impl Default for RelocationBuffer {
    fn default() -> Self {
        Self::new()
    }
}

/// Kinds of relocations, in the order in which a file has them. It can have more, which a loader
/// has to skip.
#[derive(Clone, Copy)]
enum Kind {
    Absolute,
    Relative,
}

/// What a program gets to know about the console and its start.
#[derive(Clone, Copy, Debug)]
pub struct Environment<'a> {
    /// Number of arguments, then their texts.
    pub arguments: &'a [u8; ARGUMENTS_SIZE],
    pub is_new_3ds: bool,
}

/// An opened 3DSX file.
///
/// In memory its segments follow each other, rounded up to whole pages. Behind them is one more
/// page for the arguments, which belongs to the data.
#[derive(Clone, Copy, Debug)]
pub struct Executable {
    header: Header,
    segment_pages: [u32; 3],
    size: u32,
}

impl Executable {
    /// `None` if the file is not a program or too large for the address space.
    #[doc(alias = "Ldr_Get3dsxSize")]
    pub fn open(file: &impl File) -> Option<Self> {
        let mut header = Header::zeroed();
        file.read_exact(0, bytes_of_mut(&mut header))?;
        if header.magic != MAGIC {
            return None;
        }
        let segment_pages = header.segment_sizes.map(|size| size.div_ceil(PAGE_SIZE));
        // Each is at most 2^20, so the sum fits.
        let pages = segment_pages.iter().sum::<u32>() + 1;
        Some(Self {
            header,
            segment_pages,
            size: pages.checked_mul(PAGE_SIZE)?,
        })
    }

    /// Bytes of memory that the program needs.
    pub const fn size(&self) -> u32 {
        self.size
    }

    /// Numbers of pages of the code, the read-only data and the data.
    pub const fn segment_pages(&self) -> [u32; 3] {
        let [text, rodata, data] = self.segment_pages;
        [text, rodata, data + 1]
    }

    /// Loads the program into `image`, which must have [`Self::size`] bytes. The program sees it
    /// at `base`.
    #[doc(alias = "Ldr_CodesetFrom3dsx")]
    pub fn load(
        &self,
        file: &impl File,
        image: &mut [u8],
        base: u32,
        environment: Environment<'_>,
        buffer: &mut RelocationBuffer,
    ) -> Option<()> {
        let header = &self.header;
        let image = image.get_mut(..self.size as usize)?;
        let extra_page = image.len() - PAGE_SIZE as usize;
        let mut offset = u32::from(header.header_size);
        let mut read = |target: &mut [u8]| {
            file.read_exact(offset.into(), target)?;
            offset = offset.wrapping_add(target.len() as u32);
            Some(())
        };

        // The numbers of relocations stay in the last page while this needs them.
        let header_size = usize::from(header.relocation_header_size);
        let kinds = header_size / 4;
        if 3 * 4 * kinds > PAGE_SIZE as usize {
            return None;
        }
        let count_place = |segment: usize, kind: usize| extra_page + 4 * (segment * kinds + kind);
        for segment in 0..3 {
            read(&mut image[count_place(segment, 0)..][..header_size])?;
        }

        let [text, rodata, data] = header.segment_sizes;
        let mut starts = [0; 4];
        for (index, size) in [text, rodata, data.checked_sub(header.bss_size)?]
            .into_iter()
            .enumerate()
        {
            read(&mut image[starts[index]..][..size as usize])?;
            starts[index + 1] = starts[index] + (self.segment_pages[index] * PAGE_SIZE) as usize;
        }

        let mut relocations = Relocations {
            file,
            offset,
            base,
            buffer,
        };
        for segment in 0..3 {
            for index in 0..kinds {
                let count = word(image, count_place(segment, index))?;
                let kind = match index {
                    0 => Kind::Absolute,
                    1 => Kind::Relative,
                    // Tools never made these, so nobody noticed that the size of one is missing.
                    _ => {
                        relocations.offset = relocations.offset.wrapping_add(count);
                        continue;
                    }
                };
                let end = starts[segment + 1];
                relocations.apply(&mut image[..end], starts[segment], count, kind)?;
            }
        }

        if let Some(parameters) = Parameters::of(image) {
            let extra_address = base.wrapping_add(extra_page as u32);
            let page = &mut image[extra_page..];
            page.fill(0);
            page[..ARGUMENTS_SIZE].copy_from_slice(environment.arguments);
            parameters.fill(image, extra_address, environment.is_new_3ds);
        }
        Some(())
    }
}

struct Relocations<'a, F> {
    file: &'a F,
    offset: u32,
    base: u32,
    buffer: &'a mut RelocationBuffer,
}

impl<F: File> Relocations<'_, F> {
    /// Applies the next `count` relocations to the segment from `position` to the end of `image`.
    fn apply(
        &mut self,
        image: &mut [u8],
        mut position: usize,
        count: u32,
        kind: Kind,
    ) -> Option<()> {
        let mut left = usize::try_from(count.cast_signed()).ok()?;
        while left != 0 {
            let count = left.min(self.buffer.0.len());
            left -= count;
            let relocations = &mut self.buffer.0[..count];
            let bytes = cast_slice_mut(relocations);
            self.file.read_exact(self.offset.into(), bytes)?;
            self.offset = self.offset.wrapping_add(bytes.len() as u32);

            // Files can go on behind the end of the segment. The rest has no effect then.
            for relocation in relocations {
                position += 4 * usize::from(relocation.skip);
                for _ in 0..relocation.patch {
                    let Some(place) = image.get_mut(position..).and_then(<[u8]>::first_chunk_mut)
                    else {
                        break;
                    };
                    let value = u32::from_le_bytes(*place);
                    let address = self.base.wrapping_add(position as u32);
                    *place = relocate(value, self.base, address, kind)?.to_le_bytes();
                    position += 4;
                }
            }
        }
        Some(())
    }
}

/// `value` is an offset from the start of the program, with a subtype in the highest four bits.
#[doc(alias = "TranslateAddr")]
fn relocate(value: u32, base: u32, place: u32, kind: Kind) -> Option<u32> {
    let target = base.wrapping_add(value & 0x0FFF_FFFF);
    match (kind, value >> 28) {
        (Kind::Absolute, 0) => Some(target),
        (Kind::Relative, 0) => Some(target.wrapping_sub(place)),
        // For exception tables, which have offsets of 31 bits.
        (Kind::Relative, 1) => Some(target.wrapping_sub(place) & 0x7FFF_FFFF),
        _ => None,
    }
}

/// A structure behind the first instruction, which homebrew has for its loader to fill.
#[doc(alias = "PrmStruct")]
#[derive(Clone, Copy, Pod, Zeroable)]
#[repr(C)]
struct Parameters {
    magic: [u8; 4],
    service_override: u32,
    application_id: u32,
    heap_size: u32,
    linear_heap_size: u32,
    arguments: u32,
    flags: u32,
}

impl Parameters {
    const MAGIC: [u8; 4] = *b"_prm";
    /// Tells the program to go back to its caller through APT.
    #[doc(alias = "RUNFLAG_APTCHAINLOAD")]
    const APT_CHAINLOAD: u32 = 1 << 2;
    const OFFSET: usize = 4;

    fn of(image: &[u8]) -> Option<Self> {
        let bytes = image.get(Self::OFFSET..)?.get(..size_of::<Self>())?;
        let parameters: Self = bytemuck::pod_read_unaligned(bytes);
        (parameters.magic == Self::MAGIC).then_some(parameters)
    }

    /// `extra_address` is the page with the arguments, whose last word is the empty list of
    /// services that a caller can hand over.
    fn fill(mut self, image: &mut [u8], extra_address: u32, is_new_3ds: bool) {
        const MIB: u32 = 1024 * 1024;
        self.service_override = extra_address.wrapping_add(PAGE_SIZE - 4);
        self.arguments = extra_address;
        self.flags |= Self::APT_CHAINLOAD;
        (self.heap_size, self.linear_heap_size) = if is_new_3ds {
            (48 * MIB, 64 * MIB)
        } else {
            (24 * MIB, 32 * MIB)
        };
        image[Self::OFFSET..][..size_of::<Self>()].copy_from_slice(bytemuck::bytes_of(&self));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::MemoryFile;
    use bytemuck::bytes_of;
    use std::vec;
    use std::vec::Vec;

    const BASE: u32 = 0x10_0000;
    const SKIP_ONE: Relocation = Relocation { skip: 1, patch: 0 };

    fn patch(patch: u16) -> Relocation {
        Relocation { skip: 0, patch }
    }

    /// `text`, eight bytes of read-only data, four bytes of data, and four of `.bss`.
    fn program(text: &[u32], relocations: [&[Relocation]; 2]) -> Vec<u8> {
        let header = Header {
            magic: MAGIC,
            header_size: 32,
            relocation_header_size: 8,
            segment_sizes: [4 * text.len() as u32, 8, 8],
            bss_size: 4,
            ..Header::zeroed()
        };
        let mut bytes = bytes_of(&header).to_vec();
        let counts = [relocations[0].len() as u32, relocations[1].len() as u32];
        bytes.extend(bytes_of(&[counts, [0; 2], [0; 2]]));
        for word in text.iter().chain(&[0xAA, 0xBB, 0xCC]) {
            bytes.extend(word.to_le_bytes());
        }
        for relocation in relocations.concat() {
            bytes.extend(bytes_of(&relocation));
        }
        bytes
    }

    fn load(bytes: &[u8]) -> Option<Vec<u32>> {
        let file = MemoryFile::new(bytes);
        let executable = Executable::open(&file)?;
        let mut image = vec![0; executable.size() as usize];
        let mut arguments = [0; ARGUMENTS_SIZE];
        arguments[0] = 1;
        let environment = Environment {
            arguments: &arguments,
            is_new_3ds: true,
        };
        let mut buffer = RelocationBuffer::new();
        executable.load(&file, &mut image, BASE, environment, &mut buffer)?;
        let words = image.as_chunks().0;
        Some(words.iter().map(|&word| u32::from_le_bytes(word)).collect())
    }

    #[test]
    fn segments_start_at_pages() {
        let words = load(&program(&[1, 2], [&[], &[]])).unwrap();
        assert_eq!(words.len(), 0x1000);
        assert_eq!(words[..3], [1, 2, 0]);
        assert_eq!(words[0x400..0x403], [0xAA, 0xBB, 0]);
        assert_eq!(words[0x800..0x802], [0xCC, 0]);
        assert!(words[0xC00..].iter().all(|&word| word == 0));
    }

    #[test]
    fn relocations() {
        let absolute = [patch(2), SKIP_ONE, patch(1)];
        let relative = [SKIP_ONE, SKIP_ONE, patch(1), SKIP_ONE, patch(1)];
        let text = [0x1000, 0x2004, 0x1004, 0x2000, 0x1000_0000];
        let words = load(&program(&text, [&absolute, &[]])).unwrap();
        assert_eq!(
            words[..5],
            [0x10_1000, 0x10_2004, 0x1004, 0x10_2000, 0x1000_0000]
        );

        let words = load(&program(&text, [&[], &relative])).unwrap();
        let expected = [0x1000, 0x2004, 0xFFC, 0x2000, 0x7FFF_FFF0];
        assert_eq!(words[..5], expected);
    }

    #[test]
    fn parameters() {
        let magic = u32::from_le_bytes(Parameters::MAGIC);
        let text = [0xEA00_0006, magic, 0, 5, 0, 0, 0, 3];
        let words = load(&program(&text, [&[], &[]])).unwrap();
        let expected = [
            0xEA00_0006,
            magic,
            0x10_3FFC,
            5,
            48 << 20,
            64 << 20,
            0x10_3000,
            7,
        ];
        assert_eq!(words[..8], expected);
        assert_eq!(words[0xC00..0xC02], [1, 0]);
    }

    #[test]
    fn damaged_files() {
        let good = program(&[0x2000_0000, 2], [&[], &[]]);
        assert!(load(&good).is_some());
        assert_eq!(load(&good[..good.len() - 1]), None);
        assert_eq!(load(&good[..31]), None);
        // Magic, size of the segments, size of `.bss`.
        for (offset, value) in [(0, 0), (0x13, 0xFF), (0x1C, 9)] {
            let mut bad = good.clone();
            bad[offset] = value;
            assert_eq!(load(&bad), None);
        }
        // An unknown subtype, and relocations that are not in the file.
        assert_eq!(load(&program(&[0x2000_0000, 2], [&[patch(1)], &[]])), None);
        let mut bad = good;
        bad[32] = 1;
        assert_eq!(load(&bad), None);
    }

    #[test]
    fn relocations_stay_inside() {
        let far = Relocation { skip: !0, patch: 9 };
        let words = load(&program(&[1, 2], [&[far, patch(!0)], &[]])).unwrap();
        assert_eq!(words[..2], [1, 2]);
        assert_eq!(words[0x400], 0xAA);
    }
}
