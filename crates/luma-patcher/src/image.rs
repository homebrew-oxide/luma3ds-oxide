// SPDX-License-Identifier: MIT
// Copyright (c) 2016 Yifan Lu
// Copyright (c) 2016-2020 AuroraWright, TuxSH

use core::ops::Range;

use ctru_services::exheader::CodeSetInfo;

use crate::PAGE_SIZE;

/// Reads a little endian word, which does not need to be aligned.
pub(crate) fn word(bytes: &[u8], at: usize) -> Option<u32> {
    let bytes = bytes.get(at..)?.first_chunk()?;
    Some(u32::from_le_bytes(*bytes))
}

/// First position of `pattern` in `bytes`.
#[doc(alias = "memsearch")]
pub(crate) fn find(bytes: &[u8], pattern: &[u8]) -> Option<usize> {
    // Boyer-Moore-Horspool: the byte under the last position of the pattern tells how far the
    // pattern can move. All patterns are short enough for one byte.
    let (&last, front) = pattern.split_last()?;
    let mut steps = [pattern.len() as u8; 256];
    for (index, &byte) in front.iter().enumerate() {
        steps[usize::from(byte)] = (front.len() - index) as u8;
    }
    let mut end = front.len();
    while let Some(&byte) = bytes.get(end) {
        if byte == last && bytes[..end].ends_with(front) {
            return Some(end - front.len());
        }
        end += usize::from(steps[usize::from(byte)]);
    }
    None
}

/// A loaded program. Its sections follow each other and start at whole pages.
pub(crate) struct Image<'a> {
    pub bytes: &'a mut [u8],
    pub text: usize,
    pub rodata: Range<usize>,
    pub data: Range<usize>,
}

impl<'a> Image<'a> {
    /// `None` if the sections are larger than the image.
    pub fn new(bytes: &'a mut [u8], sections: &CodeSetInfo) -> Option<Self> {
        let next = |start: usize, size: u32| {
            let end = start.checked_add(size as usize)?;
            (end <= bytes.len()).then_some(start..end)
        };
        let page = PAGE_SIZE as usize;
        let text = next(0, sections.text.size)?;
        let rodata = next(text.end.next_multiple_of(page), sections.rodata.size)?;
        let data = next(rodata.end.next_multiple_of(page), sections.data.size)?;
        Some(Self {
            bytes,
            text: text.end,
            rodata,
            data,
        })
    }

    pub fn text(&self) -> &[u8] {
        &self.bytes[..self.text]
    }

    pub fn word(&self, at: usize) -> Option<u32> {
        word(self.bytes, at)
    }

    pub fn write(&mut self, at: usize, bytes: &[u8]) -> Option<()> {
        let target = self.bytes.get_mut(at..)?.get_mut(..bytes.len())?;
        target.copy_from_slice(bytes);
        Some(())
    }

    pub fn set_word(&mut self, at: usize, value: u32) -> Option<()> {
        self.write(at, &value.to_le_bytes())
    }

    pub fn find(&self, range: Range<usize>, pattern: &[u8]) -> Option<usize> {
        let start = range.start;
        find(self.bytes.get(range)?, pattern).map(|at| start + at)
    }

    /// Writes `replacement` at `offset` from each of the first `limit` places where `range` has
    /// `pattern`. Returns the number of places.
    #[doc(alias = "patchMemory")]
    pub fn replace(
        &mut self,
        mut range: Range<usize>,
        pattern: &[u8],
        offset: isize,
        replacement: &[u8],
        limit: usize,
    ) -> usize {
        for count in 0..limit {
            let place = self.find(range.clone(), pattern).and_then(|at| {
                self.write(at.checked_add_signed(offset)?, replacement)?;
                Some(at)
            });
            match place {
                Some(at) => range.start = at + pattern.len(),
                None => return count,
            }
        }
        limit
    }

    /// Writes `replacement` at `offset` from the first `pattern` in the code.
    pub fn replace_in_code(
        &mut self,
        pattern: &[u8],
        offset: isize,
        replacement: &[u8],
    ) -> Option<()> {
        (self.replace(0..self.text, pattern, offset, replacement, 1) == 1).then_some(())
    }

    /// Start of the function that has the instruction before `position`, which is the last `push`
    /// up to there.
    #[doc(alias = "findFunctionStart")]
    pub fn function_start(&self, position: usize) -> Option<usize> {
        const PUSH: [u8; 2] = 0xE92D_u16.to_le_bytes();
        let mut start = position;
        while start >= 4 {
            start -= 4;
            if self.bytes.get(start + 2..start + 4)? == PUSH {
                return Some(start);
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::sections;
    use std::vec;

    #[test]
    fn finds_the_first_place() {
        assert_eq!(find(b"abcabd", b"abd"), Some(3));
        assert_eq!(find(b"aaab", b"ab"), Some(2));
        assert_eq!(find(b"xyz", b"z"), Some(2));
        assert_eq!(find(b"ab", b"abc"), None);
        assert_eq!(find(b"", b"a"), None);
    }

    #[test]
    fn replaces_only_inside_the_image() {
        let mut bytes = vec![0; 0x3000];
        bytes[2..4].copy_from_slice(b"ab");
        bytes[0x800..0x802].copy_from_slice(b"ab");
        let mut image = Image::new(&mut bytes, &sections(0x900, 0x10, 0x10)).unwrap();
        assert_eq!(image.replace(0..0x900, b"ab", -3, b"X", 2), 0);
        assert_eq!(image.replace(0..0x900, b"ab", 1, b"Xa", 3), 2);
        assert_eq!(&image.bytes[2..5], b"aXa");
        assert_eq!(image.rodata, 0x1000..0x1010);
        assert_eq!(image.data, 0x2000..0x2010);
    }

    #[test]
    fn sections_have_to_fit() {
        let mut bytes = vec![0; 0x3000];
        assert!(Image::new(&mut bytes, &sections(0x1001, 0x1000, 1)).is_none());
        assert!(Image::new(&mut bytes, &sections(0x1001, 0, 0x1000)).is_some());
        assert!(Image::new(&mut bytes, &sections(u32::MAX, 0, 0)).is_none());
    }
}
