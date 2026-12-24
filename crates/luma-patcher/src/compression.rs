// SPDX-License-Identifier: MIT
// Copyright (c) 2016 Yifan Lu
// Copyright (c) 2016-2020 AuroraWright, TuxSH

use core::cell::Cell;

use crate::image::word;

const FOOTER_SIZE: usize = 8;
/// Shortest run that refers to earlier output, and its shortest distance.
const MIN_RUN: usize = 3;

/// Expands the compressed code of an ExeFS in place and returns its new size. The first `size`
/// bytes of `image` are what the file holds.
///
/// The format is LZSS from the end to the start, so that the output never overtakes the input.
#[doc(alias = "lzss_decompress")]
pub fn decompress(image: &mut [u8], size: usize) -> Option<usize> {
    let footer = size.checked_sub(FOOTER_SIZE)?;
    let sizes = word(image, footer)?;
    let growth = word(image, footer + 4)?;
    let start = size.checked_sub((sizes & 0xFF_FFFF) as usize)?;
    let end = size.checked_sub((sizes >> 24) as usize)?;
    let expanded_size = size.checked_add(growth as usize)?;

    // Both are parts of the image that get shorter at their ends.
    let image = Cell::from_mut(image).as_slice_of_cells();
    let mut input = &image[..end];
    let mut output = image.get(..expanded_size)?;
    while input.len() > start {
        let (flags, rest) = input.split_last()?;
        input = rest;
        // The bit after the eight flags is the last one.
        let mut flags = u32::from(flags.get()) << 24 | 1 << 23;
        loop {
            if flags >> 31 == 0 {
                let (byte, rest) = input.split_last()?;
                input = rest;
                let (target, rest) = output.split_last()?;
                output = rest;
                target.set(byte.get());
            } else {
                let (rest, [low, high]) = input.split_last_chunk()?;
                input = rest;
                let run = u16::from_le_bytes([low.get(), high.get()]);
                let length = usize::from(run >> 12) + MIN_RUN;
                let distance = usize::from(run & 0xFFF) + MIN_RUN;
                let rest = output.len().checked_sub(length)?;
                // With this length the compiler sees that both parts below are inside.
                let window = image.get(rest..)?.get(..length + distance)?;
                output = &image[..rest];
                for (target, source) in window[..length].iter().zip(&window[distance..]).rev() {
                    target.set(source.get());
                }
            }
            flags <<= 1;
            if flags == 1 << 31 || input.len() <= start {
                break;
            }
        }
    }
    Some(expanded_size)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::vec::Vec;

    fn footer(compressed: u32, growth: u32) -> [u8; FOOTER_SIZE] {
        let sizes = (FOOTER_SIZE as u32) << 24 | compressed;
        let mut bytes = [0; FOOTER_SIZE];
        bytes[..4].copy_from_slice(&sizes.to_le_bytes());
        bytes[4..].copy_from_slice(&growth.to_le_bytes());
        bytes
    }

    /// "xyz" stays as it is. Then come "cba" and a run of 18 bytes at distance 3.
    fn example() -> Vec<u8> {
        let mut bytes = b"xyz".to_vec();
        bytes.extend([0x00, 0xF0, b'a', b'b', b'c', 0b0001_0000]);
        bytes.extend(footer(14, 21 - 6 - 8));
        bytes
    }

    #[test]
    fn expands_literals_and_runs() {
        let mut image = example();
        let size = image.len();
        image.resize(64, 0);
        assert_eq!(decompress(&mut image, size), Some(24));
        assert_eq!(&image[..24], b"xyzabcabcabcabcabcabcabc");
        assert_eq!(image[24..], [0; 40]);
    }

    #[test]
    fn stays_inside_the_image() {
        let mut image = example();
        let size = image.len();
        assert_eq!(decompress(&mut image, size), None);
        assert_eq!(decompress(&mut [0; 7], 7), None);

        // The first run refers to bytes behind the image.
        let mut image = b"\xFF\xFF\x80".to_vec();
        image.extend(footer(11, 20));
        let size = image.len();
        image.resize(40, 0);
        assert_eq!(decompress(&mut image, size), None);

        // More output than announced.
        let mut image = b"\x00\x00ab\x20".to_vec();
        image.extend(footer(13, 0xFFFF_FFF0));
        image.resize(64, 0);
        assert_eq!(decompress(&mut image, 13), None);
    }
}
