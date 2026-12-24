// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH

/// Decompresses the code of a system module in place, from its end to its start.
///
/// The compressed code is in the first `size` bytes of `data`. `None` if the result does not fit or
/// if the data is damaged.
#[doc(alias = "lzss_decompress")]
pub fn decompress(data: &mut [u8], size: usize) -> Option<()> {
    let word = |offset: usize| {
        let bytes = data.get(offset..size)?.first_chunk()?;
        Some(u32::from_le_bytes(*bytes) as usize)
    };
    let sizes = word(size.checked_sub(8)?)?;
    let mut output = size.checked_add(word(size - 4)?)?;
    let mut input = size.checked_sub(sizes >> 24)?;
    // Code before this offset is not compressed.
    let start = size.checked_sub(sizes & 0xFF_FFFF)?;

    while input > start {
        input -= 1;
        let mut flags = data[input];
        for _ in 0..8 {
            if flags & 0x80 == 0 {
                input = input.checked_sub(1)?;
                output = output.checked_sub(1)?;
                *data.get_mut(output)? = data[input];
            } else {
                input = input.checked_sub(2)?;
                let [low, high] = [data[input], data[input + 1]].map(usize::from);
                let distance = ((high << 8 | low) & 0xFFF) + 2;
                for _ in 0..(high >> 4) + 3 {
                    let byte = *data.get(output + distance)?;
                    output = output.checked_sub(1)?;
                    data[output] = byte;
                }
            }
            flags <<= 1;
            if input <= start {
                break;
            }
        }
    }
    Some(())
}

#[cfg(test)]
mod tests {
    extern crate std;

    use std::vec::Vec;

    use super::*;

    #[test]
    fn literals_and_copies() {
        // Read from the end: the flags, three literals, a copy of five bytes and one more literal.
        let mut data: Vec<u8> = b"plainaL bcd\x10".to_vec();
        data[6..8].copy_from_slice(&[0x00, 0x20]);
        data.extend(((8 << 24) | (7 + 8_u32)).to_le_bytes());
        data.extend(2_u32.to_le_bytes());
        let size = data.len();
        assert_eq!(decompress(&mut data.clone(), size), None);
        data.resize(size + 2, 0);
        decompress(&mut data, size).unwrap();
        assert_eq!(data[size + 2 - 9..], *b"acdbcdbcd");
        assert_eq!(data[..5], *b"plain");
    }

    #[test]
    fn damaged_sizes() {
        for tail in [
            [0xFF, 0xFF, 0xFF, 8, 0, 0, 0, 0],
            [8, 0, 0, 0xFF, 0, 0, 0, 0],
            [16, 0, 0, 8, 0xFF, 0xFF, 0xFF, 0x7F],
        ] {
            let mut data = [0; 24];
            data[16..].copy_from_slice(&tail);
            assert_eq!(decompress(&mut data, 24), None);
        }
        assert_eq!(decompress(&mut [0; 7], 7), None);
    }
}
