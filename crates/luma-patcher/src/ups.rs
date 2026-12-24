// SPDX-License-Identifier: MIT
// Copyright (c) 2016 Yifan Lu
// Copyright (c) 2016-2020 AuroraWright, TuxSH

use crate::File;
use crate::reader::{Buffer, Reader};

const MAGIC: [u8; 4] = *b"UPS1";
/// CRC-32 of the input, the output and the patch. The loader does not check them.
const FOOTER_SIZE: u64 = 12;

/// The part of the file between magic and footer.
struct Body<'a, F> {
    reader: Reader<'a, F>,
    left: u32,
}

impl<F: File> Body<'_, F> {
    #[doc(alias = "upsReadByte")]
    fn byte(&mut self) -> Option<u8> {
        self.left = self.left.checked_sub(1)?;
        self.reader.byte()
    }

    /// Seven bits per byte, lowest first. The last byte has its highest bit set.
    #[doc(alias = "upsReadVuint")]
    fn number(&mut self) -> Option<u32> {
        let mut value = 0;
        for shift in (0..32).step_by(7) {
            let byte = self.byte()?;
            value += u64::from(byte & 0x7F) << shift;
            if byte & 0x80 != 0 {
                return value.try_into().ok();
            }
            value += 1 << (shift + 7);
            if value > u64::from(u32::MAX) {
                return None;
            }
        }
        None
    }
}

/// Applies a UPS patch to a program of `size` bytes and returns its new size.
#[doc(alias = "applyCodeUpsPatch")]
pub(crate) fn apply(
    file: &impl File,
    buffer: &mut Buffer,
    image: &mut [u8],
    size: usize,
) -> Option<usize> {
    let file_size = file.size().ok()?;
    let left = file_size.checked_sub(MAGIC.len() as u64 + FOOTER_SIZE)?;
    let mut patch = Body {
        reader: Reader::new(file, buffer),
        left: u32::try_from(file_size).is_ok().then_some(left as u32)?,
    };
    if patch.reader.array()? != MAGIC {
        return None;
    }
    let old_size = patch.number()? as usize;
    let new_size = patch.number()? as usize;
    if old_size != size || new_size > image.len() {
        return None;
    }

    // The records cover the larger one of both files. Behind the end of a file are zeros.
    if new_size > old_size {
        image[old_size..new_size].fill(0);
    }
    let image = &mut image[..new_size.max(old_size)];
    let mut offset = 0;
    while patch.left != 0 {
        let skip = patch.number()? as usize;
        if skip > image.len() - offset {
            return None;
        }
        offset += skip;
        if offset == image.len() {
            if patch.left != 0 {
                return None;
            }
            break;
        }
        loop {
            match patch.byte()? {
                // The end of a record stands for one byte that stays as it is.
                0 => {
                    offset = image.len().min(offset + 1);
                    break;
                }
                mask => {
                    *image.get_mut(offset)? ^= mask;
                    offset += 1;
                }
            }
        }
    }
    Some(new_size)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::MemoryFile;
    use std::vec::Vec;

    fn run(body: &[u8], image: &mut [u8], size: usize) -> Option<usize> {
        let bytes: Vec<u8> = [&MAGIC, body, &[0; 12]].concat();
        apply(&MemoryFile::new(&bytes), &mut Buffer::new(), image, size)
    }

    #[test]
    fn numbers() {
        let read = |bytes: &[u8]| {
            let file = MemoryFile::new(bytes);
            let mut buffer = Buffer::new();
            let reader = Reader::new(&file, &mut buffer);
            let left = bytes.len() as u32;
            Body { reader, left }.number()
        };
        assert_eq!(read(&[0x80]), Some(0));
        assert_eq!(read(&[0x7F, 0x80]), Some(0xFF));
        assert_eq!(read(&[0x00, 0x80]), Some(0x80));
        assert_eq!(read(&[0x7F, 0x7E, 0x7E, 0x7E, 0x8E]), Some(u32::MAX));
        assert_eq!(read(&[0x00, 0x7F, 0x7E, 0x7E, 0x8E]), None);
        assert_eq!(read(&[0, 0, 0, 0, 0, 0x80]), None);
        assert_eq!(read(&[0x00]), None);
    }

    #[test]
    fn changes_and_grows() {
        let mut image = *b"abcdef??";
        // 6 bytes become 8. Skip one, change two, skip two of which one ends the record.
        let body = [0x86, 0x88, 0x81, 1, 2, 0, 0x81, b'X', b'Y', b'Z', 0];
        assert_eq!(run(&body, &mut image, 6), Some(8));
        assert_eq!(
            image,
            [
                b'a',
                b'b' ^ 1,
                b'c' ^ 2,
                b'd',
                b'e',
                b'f' ^ b'X',
                b'Y',
                b'Z'
            ]
        );
    }

    #[test]
    fn damaged_patches() {
        let mut image = [0; 8];
        // Another size, too large, a skip behind the end, a record without end, a change behind
        // the end, data behind the last byte.
        for body in [
            &[0x85, 0x86][..],
            &[0x86, 0x89],
            &[0x86, 0x86, 0x87, 0],
            &[0x86, 0x86, 0x80, 0x01],
            &[0x86, 0x86, 0x85, 1, 1, 0],
            &[0x86, 0x86, 0x86, 0],
        ] {
            assert_eq!(run(body, &mut image, 6), None, "{body:?}");
        }
        assert_eq!(run(&[0x86, 0x86, 0x86], &mut image, 6), Some(6));
        let short = MemoryFile::new(b"UPS1\x80\x80\0\0\0\0\0\0\0\0\0");
        assert_eq!(apply(&short, &mut Buffer::new(), &mut image, 0), None);
    }
}
