// SPDX-License-Identifier: MIT
// Copyright (c) 2016 Yifan Lu
// Copyright (c) 2016-2020 AuroraWright, TuxSH

use luma_abi::crc::crc32;

/// CRC-32 of the source, the target and the patch. The loader does not check the last one.
const FOOTER_SIZE: usize = 12;

struct Patch<'a> {
    bytes: &'a [u8],
    position: usize,
}

impl<'a> Patch<'a> {
    fn bytes(&mut self, count: usize) -> Option<&'a [u8]> {
        let bytes = self.bytes.get(self.position..)?.get(..count)?;
        self.position += count;
        Some(bytes)
    }

    /// Seven bits per byte, lowest first. The last byte has its highest bit set. A number that the
    /// end of the file cuts off counts as it is.
    #[doc(alias = "ReadNumber")]
    fn number(&mut self) -> u32 {
        let (mut value, mut unit) = (0u32, 1u32);
        while let Some(&[byte]) = self.bytes(1) {
            value = value.wrapping_add(u32::from(byte & 0x7F).wrapping_mul(unit));
            if byte & 0x80 != 0 {
                break;
            }
            unit <<= 7;
            value = value.wrapping_add(unit);
        }
        value
    }

    /// Moves `offset` by a number whose lowest bit is the sign.
    fn relative(&mut self, offset: usize) -> Option<usize> {
        let number = self.number();
        let distance = (number >> 1) as usize;
        if number & 1 == 0 {
            offset.checked_add(distance)
        } else {
            offset.checked_sub(distance)
        }
    }
}

/// Builds the program in `target` out of `source` and a BPS patch. Returns its size.
///
/// The rest of `target` is zero afterwards.
#[doc(alias = "PatchApplier")]
pub(crate) fn apply(source: &[u8], target: &mut [u8], patch: &[u8]) -> Option<usize> {
    let mut patch = Patch {
        bytes: patch,
        position: 0,
    };
    if patch.bytes(4)? != b"BPS1" {
        return None;
    }
    let source_size = patch.number() as usize;
    let target_size = patch.number() as usize;
    let metadata_size = patch.number();
    if source_size > source.len() || target_size > target.len() || metadata_size != 0 {
        return None;
    }
    let commands_end = patch.bytes.len().checked_sub(FOOTER_SIZE)?;
    let checksum = |at: usize| crate::image::word(patch.bytes, commands_end + at);
    let (source_checksum, target_checksum) = (checksum(0)?, checksum(4)?);
    if crc32(&source[..source_size]) != source_checksum {
        return None;
    }

    target.fill(0);
    let mut position = 0;
    let mut source_offset = 0;
    let mut target_offset = 0;
    while patch.position < commands_end {
        let command = patch.number();
        let length = (command >> 2) as usize + 1;
        let end = position + length;
        if end > target.len() {
            return None;
        }
        let output = position..end;
        match command & 3 {
            0 => target[output.clone()].copy_from_slice(source.get(output)?),
            1 => target[output].copy_from_slice(patch.bytes(length)?),
            2 => {
                source_offset = patch.relative(source_offset)?;
                let input = source_offset..source_offset.checked_add(length)?;
                source_offset = input.end;
                target[output].copy_from_slice(source.get(input)?);
            }
            _ => {
                target_offset = patch.relative(target_offset)?;
                let end = target_offset.checked_add(length)?;
                if end > target.len() {
                    return None;
                }
                // The input can overlap the output to repeat what was written just now.
                for index in 0..length {
                    target[position + index] = target[target_offset + index];
                }
                target_offset = end;
            }
        }
        position = end;
    }
    (crc32(&target[..target_size]) == target_checksum).then_some(target_size)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::vec::Vec;

    fn number(mut value: u32) -> Vec<u8> {
        let mut bytes = Vec::new();
        loop {
            let low = (value & 0x7F) as u8;
            value >>= 7;
            if value == 0 {
                bytes.push(low | 0x80);
                return bytes;
            }
            bytes.push(low);
            value -= 1;
        }
    }

    fn patch(source: &[u8], target: &[u8], commands: &[&[u8]]) -> Vec<u8> {
        let mut bytes = b"BPS1".to_vec();
        for size in [source.len(), target.len(), 0] {
            bytes.extend(number(size as u32));
        }
        bytes.extend(commands.concat());
        for checksum in [crc32(source), crc32(target), 0] {
            bytes.extend(checksum.to_le_bytes());
        }
        bytes
    }

    #[test]
    fn numbers() {
        for value in [0, 1, 127, 128, 16511, 16512, 0x1234_5678, u32::MAX] {
            let bytes = number(value);
            let mut patch = Patch {
                bytes: &bytes,
                position: 0,
            };
            assert_eq!(patch.number(), value);
        }
    }

    const SOURCE: &[u8] = b"abcdefgh";
    const TARGET: &[u8] = b"abcXYXYXYXbcgh";

    fn commands() -> [&'static [u8]; 5] {
        [
            &[2 << 2 | 0x80],                    // three bytes from the same place
            &[1 << 2 | 1 | 0x80, b'X', b'Y'],    // two new ones
            &[4 << 2 | 3 | 0x80, 3 << 1 | 0x80], // five from three bytes on in the target
            &[1 << 2 | 2 | 0x80, 1 << 1 | 0x80], // two from one byte on in the source
            &[1 << 2 | 2 | 0x80, 3 << 1 | 0x80], // two from three bytes further
        ]
    }

    #[test]
    fn all_commands() {
        let mut target = [0xFF; 16];
        let patch = patch(SOURCE, TARGET, &commands());
        assert_eq!(apply(SOURCE, &mut target, &patch), Some(14));
        assert_eq!(&target[..14], TARGET);
        assert_eq!(target[14..], [0, 0]);
    }

    #[test]
    fn damaged_patches() {
        let good = patch(SOURCE, TARGET, &commands());
        for index in 0..good.len() - 4 {
            let mut bad = good.clone();
            bad[index] ^= 0x41;
            let result = apply(SOURCE, &mut [0; 16], &bad);
            assert_eq!(result, None, "byte {index}");
        }
        for len in 0..good.len() {
            assert_eq!(apply(SOURCE, &mut [0; 16], &good[..len]), None);
        }
    }

    #[test]
    fn copies_stay_inside() {
        for command in [
            &[1 << 2 | 0x80, 2 << 2 | 2 | 0x80, 1 << 1 | 1 | 0x80][..],
            &[2 << 2 | 2 | 0x80, 7 << 1 | 0x80],
            &[2 << 2 | 3 | 0x80, 15 << 1 | 0x80],
            &[2 << 2 | 3 | 0x80, 1 << 1 | 1 | 0x80],
            &[16 << 2 | 0x80],
        ] {
            let patch = patch(SOURCE, &[0; 3], &[command]);
            assert_eq!(apply(SOURCE, &mut [0; 16], &patch), None);
        }
    }
}
