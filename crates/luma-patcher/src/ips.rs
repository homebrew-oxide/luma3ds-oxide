// SPDX-License-Identifier: MIT
// Copyright (c) 2016 Yifan Lu
// Copyright (c) 2016-2020 AuroraWright, TuxSH

use crate::File;
use crate::reader::{Buffer, Reader};

fn number(bytes: &[u8]) -> usize {
    bytes
        .iter()
        .fold(0, |value, &byte| value << 8 | usize::from(byte))
}

/// Applies an IPS patch to a program of `size` bytes and returns its new size.
#[doc(alias = "applyCodeIpsPatch")]
pub(crate) fn apply(
    file: &impl File,
    buffer: &mut Buffer,
    image: &mut [u8],
    mut size: usize,
) -> Option<usize> {
    let mut patch = Reader::new(file, buffer);
    if patch.array()? != *b"PATCH" {
        return None;
    }
    loop {
        let offset = patch.array::<3>()?;
        if offset == *b"EOF" {
            return finish(&mut patch, image, size);
        }
        let offset = number(&offset);
        let length = number(&patch.array::<2>()?);
        if length == 0 {
            let [high, low, value] = patch.array()?;
            grow(image, &mut size, offset, number(&[high, low]))?.fill(value);
        } else {
            patch.read(grow(image, &mut size, offset, length)?)?;
        }
    }
}

/// The part of the image that a record changes. A record behind the end of the program makes it
/// longer, with zeros in the gap, like patchers on a computer do. Empty records change nothing.
#[doc(alias = "ipsGrowToFit")]
fn grow<'a>(
    image: &'a mut [u8],
    size: &mut usize,
    offset: usize,
    length: usize,
) -> Option<&'a mut [u8]> {
    let end = offset + length;
    if end > image.len() {
        return None;
    }
    if length != 0 {
        if offset > *size {
            image[*size..offset].fill(0);
        }
        *size = end.max(*size);
    }
    Some(&mut image[offset..end])
}

/// Some patches have the size of the result behind the end marker. Anything else is damaged.
fn finish(patch: &mut Reader<impl File>, image: &mut [u8], size: usize) -> Option<usize> {
    let mut trailer = [0; 4];
    let mut count = 0;
    while count < trailer.len()
        && let Some(byte) = patch.byte()
    {
        trailer[count] = byte;
        count += 1;
    }
    match count {
        0 => Some(size),
        3 => {
            let new_size = number(&trailer[..3]);
            if new_size > image.len() {
                return None;
            }
            image[size.min(new_size)..size.max(new_size)].fill(0);
            Some(new_size)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::MemoryFile;

    fn run(records: &[&[u8]], image: &mut [u8], size: usize) -> Option<usize> {
        let mut bytes = b"PATCH".to_vec();
        bytes.extend(records.concat());
        apply(&MemoryFile::new(&bytes), &mut Buffer::new(), image, size)
    }

    #[test]
    fn records_and_runs() {
        let mut image = *b"abcdefgh??????";
        let records: [&[u8]; 3] = [b"\0\0\x01\0\x02XY", b"\0\0\x0A\0\0\0\x02z", b"EOF"];
        assert_eq!(run(&records, &mut image, 8), Some(12));
        assert_eq!(&image, b"aXYdefgh\0\0zz??");
    }

    #[test]
    fn size_behind_the_marker() {
        let mut image = *b"abcdefgh??";
        assert_eq!(run(&[b"EOF\0\0\x05"], &mut image, 8), Some(5));
        assert_eq!(&image, b"abcde\0\0\0??");
        assert_eq!(run(&[b"EOF\0\0\x09"], &mut image, 5), Some(9));
        assert_eq!(&image, b"abcde\0\0\0\0?");
        assert_eq!(run(&[b"EOF\0\0\x0B"], &mut image, 8), None);
        assert_eq!(run(&[b"EOF\0"], &mut image, 8), None);
        assert_eq!(run(&[b"EOF\0\0\x05\0"], &mut image, 8), None);
    }

    #[test]
    fn damaged_patches() {
        let mut image = [0; 16];
        assert_eq!(run(&[b"\0\0\x0F\0\x02XY", b"EOF"], &mut image, 16), None);
        assert_eq!(image, [0; 16]);
        assert_eq!(run(&[b"\0\0\x01\0\x02X"], &mut image, 16), None);
        assert_eq!(run(&[], &mut image, 16), None);
        let file = MemoryFile::new(b"PATCX");
        assert_eq!(apply(&file, &mut Buffer::new(), &mut image, 16), None);
    }

    #[test]
    fn empty_runs_do_not_grow_the_program() {
        let mut image = [1; 16];
        let records: [&[u8]; 2] = [b"\0\0\x10\0\0\0\0\x05", b"EOF"];
        assert_eq!(run(&records, &mut image, 4), Some(4));
        assert_eq!(image, [1; 16]);
    }
}
