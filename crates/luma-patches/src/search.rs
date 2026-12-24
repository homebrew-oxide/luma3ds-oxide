// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2020 Aurora Wright, TuxSH

/// Offset of the first `pattern` in `data`, with the algorithm of Boyer, Moore and Horspool.
///
/// # Panics
///
/// If the pattern is empty.
#[doc(alias = "memsearch")]
pub fn find(data: &[u8], pattern: &[u8]) -> Option<usize> {
    let (&last, start) = pattern.split_last().expect("empty pattern");
    let mut skip = [pattern.len(); 256];
    for (index, &byte) in start.iter().enumerate() {
        skip[usize::from(byte)] = start.len() - index;
    }
    let mut offset = 0;
    while let Some(window) = data.get(offset..offset + pattern.len()) {
        let end = window[start.len()];
        if end == last && window.starts_with(start) {
            return Some(offset);
        }
        offset += skip[usize::from(end)];
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_first_match() {
        assert_eq!(find(b"aabaabaaab", b"aaab"), Some(6));
        assert_eq!(find(b"abcabc", b"abc"), Some(0));
        assert_eq!(find(b"xxabc", b"abc"), Some(2));
        assert_eq!(find(b"xxab", b"abc"), None);
        assert_eq!(find(b"ab", b"abc"), None);
        assert_eq!(find(b"", b"a"), None);
        assert_eq!(find(b"cba", b"a"), Some(2));
    }

    #[test]
    fn agrees_with_a_simple_search() {
        let mut seed = 1u32;
        for _ in 0..2000 {
            let mut next = |limit: u32| {
                seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
                (seed >> 16) % limit
            };
            let data: [u8; 24] = core::array::from_fn(|_| next(3) as u8);
            let pattern: [u8; 4] = core::array::from_fn(|_| next(3) as u8);
            let pattern = &pattern[..1 + next(4) as usize];
            let simple = data.windows(pattern.len()).position(|w| w == pattern);
            assert_eq!(find(&data, pattern), simple);
        }
    }
}
