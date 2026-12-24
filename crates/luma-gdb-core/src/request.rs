// SPDX-License-Identifier: MIT OR GPL-2.0-or-later
// Copyright (C) 2016-2020 Aurora Wright, TuxSH
//! Reading of received packets.

use crate::Errno;
use crate::text::until_zero;

/// Largest packet that is received, with `$` and the checksum.
#[doc(alias = "GDB_BUF_LEN")]
pub(crate) const BUFFER_SIZE: usize = 1024 + 4;

/// What follows the name of a command in a packet.
///
/// The original replaces the `#` with a zero byte and leaves everything after it in the buffer.
/// Some of its commands read on from there, so this goes up to the end of the buffer.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Request<'a>(&'a [u8]);

/// How to read a number.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Base {
    Hex,
    /// With an optional sign and `0x`.
    PrefixedHex,
    /// The prefix decides. A sign is fine as well.
    Any,
}

pub(crate) const fn is_space(byte: u8) -> bool {
    matches!(byte, 9..=13 | b' ')
}

fn hex_digit(byte: u8) -> Option<u8> {
    char::from(byte).to_digit(16).map(|digit| digit as u8)
}

impl<'a> Request<'a> {
    pub const fn new(bytes: &'a [u8]) -> Self {
        Self(bytes)
    }

    /// The byte at `index`, or zero after the end of the buffer.
    pub fn at(self, index: usize) -> u8 {
        self.0.get(index).copied().unwrap_or(0)
    }

    pub fn skip(self, count: usize) -> Self {
        Self(self.0.get(count..).unwrap_or_default())
    }

    pub fn is_empty(self) -> bool {
        self.at(0) == 0
    }

    /// How many bytes there are up to the end of the buffer.
    pub fn capacity(self) -> usize {
        self.0.len()
    }

    /// Everything up to the first zero.
    #[inline(never)]
    pub fn text(self) -> &'a [u8] {
        until_zero(self.0)
    }

    /// Everything up to the end of the packet, which can include zeros. The buffer has `behind`
    /// more bytes after that.
    pub fn data(self, behind: usize) -> &'a [u8] {
        &self.0[..self.0.len().saturating_sub(behind)]
    }

    /// Splits the text at the first of `separators`, which neither part has.
    #[inline(never)]
    pub fn split(self, separators: &[u8]) -> (&'a [u8], Option<Self>) {
        let text = self.text();
        match text.iter().position(|byte| separators.contains(byte)) {
            Some(end) => (&text[..end], Some(self.skip(end + 1))),
            None => (text, None),
        }
    }

    /// Reads a number of at most `max`. Returns it with its length, which is zero if there is no
    /// digit.
    #[doc(alias("xstrtoul", "xstrtoull"))]
    #[inline(never)]
    pub fn number(self, base: Base, max: u64) -> Option<(u64, usize)> {
        let mut end = 0;
        while is_space(self.at(end)) {
            end += 1;
        }
        let sign = self.at(end);
        let has_sign = matches!(sign, b'-' | b'+');
        end += usize::from(has_sign);
        let has_prefix = self.at(end) == b'0' && matches!(self.at(end + 1), b'x' | b'X');
        if base == Base::Hex && (has_sign || has_prefix) {
            return None;
        }
        let radix = if has_prefix {
            end += 2;
            16
        } else if base != Base::Any {
            16
        } else if self.at(end) == b'0' {
            8
        } else {
            10
        };

        let first = end;
        let mut value = 0u64;
        while let Some(digit) = char::from(self.at(end)).to_digit(radix) {
            value = value
                .checked_mul(radix.into())?
                .checked_add(digit.into())
                .filter(|&value| value <= max)?;
            end += 1;
        }
        if sign == b'-' {
            value = value.wrapping_neg() & max;
        }
        Some((value, if end == first { 0 } else { end }))
    }

    /// Reads a number that ends at `last` or at the end of the text, where the returned rest
    /// starts.
    #[inline(never)]
    pub fn last_number(self, last: u8, base: Base, max: u64) -> Option<(u64, Self)> {
        let (value, len) = self.number(base, max)?;
        let rest = self.skip(len);
        (len != 0 && (rest.at(0) == last || rest.is_empty())).then_some((value, rest))
    }

    /// Reads hexadecimal numbers. `ends` has the character after each of them, but the last one can
    /// also end with the text. The returned rest starts there.
    #[doc(alias(
        "GDB_ParseIntegerList",
        "GDB_ParseIntegerList64",
        "GDB_ParseHexIntegerList"
    ))]
    #[inline(always)]
    pub fn hex<const N: usize>(self, ends: &[u8; N]) -> Result<([u32; N], Self), Errno> {
        let mut values = [0; N];
        let rest = self.read_numbers(ends, &mut values);
        Ok((values, rest.ok_or(Errno::Malformed)?))
    }

    /// The same for all counts, because each of them would otherwise have its own copy.
    #[inline(never)]
    fn read_numbers(self, ends: &[u8], values: &mut [u32]) -> Option<Self> {
        let mut rest = self;
        for (index, (value, &end)) in values.iter_mut().zip(ends).enumerate() {
            if index != 0 {
                if rest.is_empty() {
                    return None;
                }
                rest = rest.skip(1);
            }
            let number;
            (number, rest) = rest.last_number(end, Base::Hex, u32::MAX.into())?;
            *value = number as u32;
        }
        Some(rest)
    }

    /// Decodes hexadecimal bytes until `out` is full or something else comes. Returns how many
    /// there were.
    ///
    /// Like in the original, a wrong first digit of a byte counts as zero.
    #[doc(alias = "GDB_DecodeHex")]
    #[inline(never)]
    pub fn decode_hex(self, out: &mut [u8]) -> usize {
        for (index, byte) in out.iter_mut().enumerate() {
            let (high, low) = (self.at(2 * index), self.at(2 * index + 1));
            let Some(low) = hex_digit(low).filter(|_| high != 0) else {
                return index;
            };
            *byte = hex_digit(high).unwrap_or(0) << 4 | low;
        }
        out.len()
    }
}

/// Decodes binary data, where `}` changes the byte after it. Returns the size of the result, which
/// always fits into as many bytes as `data` has.
#[doc(alias = "GDB_UnescapeBinaryData")]
#[inline(never)]
pub(crate) fn unescape(data: Request<'_>, len: usize, out: &mut [u8]) -> usize {
    let (mut read, mut written) = (0, 0);
    while read < len {
        let mut byte = data.at(read);
        read += 1;
        if byte == b'}' {
            byte = data.at(read) ^ 0x20;
            read += 1;
        }
        out[written] = byte;
        written += 1;
    }
    written
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(text: &[u8]) -> Request<'_> {
        Request::new(text)
    }

    #[test]
    fn numbers() {
        let hex = |text| request(text).number(Base::Hex, 0xffff_ffff);
        assert_eq!(hex(b" \t1aF,"), Some((0x1af, 5)));
        assert_eq!(hex(b"ffffffff"), Some((0xffff_ffff, 8)));
        assert_eq!(hex(b"100000000"), None);
        assert_eq!(hex(b"0x10"), None);
        assert_eq!(hex(b"-1"), None);
        assert_eq!(hex(b"g"), Some((0, 0)));
        let any = |text| request(text).number(Base::Any, 0xffff_ffff);
        assert_eq!(any(b"0x10"), Some((16, 4)));
        assert_eq!(any(b"010"), Some((8, 3)));
        assert_eq!(any(b"10"), Some((10, 2)));
        assert_eq!(any(b"-1 "), Some((0xffff_ffff, 2)));
        assert_eq!(any(b"0xg"), Some((0, 0)));
    }

    #[test]
    fn lists() {
        let (values, rest) = request(b"1,2:3").hex(b",:").unwrap();
        assert_eq!((values, rest.text()), ([1, 2], &b":3"[..]));
        assert!(request(b"1,2").hex(b",:").is_ok());
        assert!(request(b"1:2").hex(b",:").is_err());
        assert!(request(b"1,2,").hex(b",:").is_err());
        assert!(request(b",2").hex(b",:").is_err());
    }

    #[test]
    fn hexadecimal_bytes() {
        let mut out = [0; 4];
        assert_eq!(request(b"0aFf1").decode_hex(&mut out), 2);
        assert_eq!(out[..2], [0x0a, 0xff]);
        assert_eq!(request(b"x1").decode_hex(&mut out), 1);
        assert_eq!(out[0], 0x01);
        assert_eq!(request(b"111x11").decode_hex(&mut out), 1);
        assert_eq!(request(b"1122334455").decode_hex(&mut out), 4);
    }

    #[test]
    fn escaped_bytes() {
        let mut out = [0; 8];
        assert_eq!(unescape(request(b"a}\x03b"), 4, &mut out), 3);
        assert_eq!(&out[..3], b"a#b");
        // The byte after the mark is missing.
        assert_eq!(unescape(request(b"}"), 1, &mut out), 1);
        assert_eq!(out[0], 0x20);
    }
}
