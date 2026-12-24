// SPDX-License-Identifier: MIT OR GPL-2.0-or-later
// Copyright (C) 2016-2020 Aurora Wright, TuxSH
//! Reading of received packets.

/// Largest packet that is received, with `$` and the checksum.
#[doc(alias = "GDB_BUF_LEN")]
pub(crate) const BUFFER_SIZE: usize = 1024 + 4;

/// What follows the name of a command in a packet.
///
/// The original replaces the `#` with a zero byte and leaves everything after it in the buffer.
/// Some of its commands read on from there, so this keeps the rest as well.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Request<'a> {
    bytes: &'a [u8],
    /// Where the packet ends.
    len: usize,
}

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
    pub fn new(bytes: &'a [u8], len: usize) -> Self {
        Self { bytes, len }
    }

    /// The byte at `index`, or zero after the end of the buffer.
    pub fn at(self, index: usize) -> u8 {
        self.bytes.get(index).copied().unwrap_or(0)
    }

    pub fn skip(self, count: usize) -> Self {
        Self {
            bytes: self.bytes.get(count..).unwrap_or_default(),
            len: self.len.saturating_sub(count),
        }
    }

    pub fn is_empty(self) -> bool {
        self.at(0) == 0
    }

    /// How many bytes there are up to the end of the buffer.
    pub fn capacity(self) -> usize {
        self.bytes.len()
    }

    /// Everything up to the first zero.
    pub fn text(self) -> &'a [u8] {
        let len = self.bytes.iter().position(|&byte| byte == 0);
        &self.bytes[..len.unwrap_or(self.bytes.len())]
    }

    /// Everything up to the end of the packet, which can include zeros.
    pub fn data(self) -> &'a [u8] {
        &self.bytes[..self.len.min(self.bytes.len())]
    }

    /// Splits the text at the first byte that `is_separator` accepts, which neither part has.
    pub fn split(self, is_separator: impl Fn(u8) -> bool) -> (&'a [u8], Option<Self>) {
        let text = self.text();
        match text.iter().position(|&byte| is_separator(byte)) {
            Some(end) => (&text[..end], Some(self.skip(end + 1))),
            None => (text, None),
        }
    }

    /// Reads a number of at most `max`. Returns it with its length, which is zero if there is no
    /// digit.
    #[doc(alias("xstrtoul", "xstrtoull"))]
    pub fn number(self, base: Base, max: u64) -> Option<(u64, usize)> {
        let mut end = 0;
        while is_space(self.at(end)) {
            end += 1;
        }
        let sign = self.at(end);
        if matches!(sign, b'-' | b'+') {
            if base == Base::Hex {
                return None;
            }
            end += 1;
        }
        let radix = if self.at(end) == b'0' && matches!(self.at(end + 1), b'x' | b'X') {
            if base == Base::Hex {
                return None;
            }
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
        let mut value = Some(0u64);
        while let Some(digit) = char::from(self.at(end)).to_digit(radix) {
            value = value
                .and_then(|value| value.checked_mul(radix.into()))
                .and_then(|value| value.checked_add(digit.into()))
                .filter(|&value| value <= max);
            end += 1;
        }
        let value = value?;
        let value = if sign == b'-' {
            value.wrapping_neg() & max
        } else {
            value
        };
        Some((value, if end == first { 0 } else { end }))
    }

    /// Reads as many numbers as there are elements, with `separator` between them. The last one
    /// ends at `last` or at the end of the text, where the returned rest starts.
    #[doc(alias("GDB_ParseIntegerList", "GDB_ParseIntegerList64"))]
    pub fn list<const N: usize>(
        self,
        separator: u8,
        last: u8,
        base: Base,
        max: u64,
    ) -> Option<([u64; N], Self)> {
        let mut rest = self;
        let mut values = [0; N];
        for (index, value) in values.iter_mut().enumerate() {
            let (number, len) = rest.number(base, max)?;
            if len == 0 {
                return None;
            }
            *value = number;
            rest = rest.skip(len);
            if index + 1 != N {
                if rest.at(0) != separator {
                    return None;
                }
                rest = rest.skip(1);
            } else if rest.at(0) != last && !rest.is_empty() {
                return None;
            }
        }
        Some((values, rest))
    }

    /// Reads hexadecimal numbers with commas between them.
    #[doc(alias = "GDB_ParseHexIntegerList")]
    pub fn hex<const N: usize>(self, last: u8) -> Option<([u32; N], Self)> {
        let (values, rest) = self.list(b',', last, Base::Hex, u32::MAX.into())?;
        Some((values.map(|value: u64| value as u32), rest))
    }

    /// Decodes hexadecimal bytes until `out` is full or something else comes. Returns how many
    /// there were.
    ///
    /// Like in the original, a wrong first digit of a byte counts as zero.
    #[doc(alias = "GDB_DecodeHex")]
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
        Request::new(text, text.len())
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
        let (values, rest) = request(b"1,2:3").hex::<2>(b':').unwrap();
        assert_eq!((values, rest.text()), ([1, 2], &b":3"[..]));
        assert!(request(b"1,2").hex::<2>(b':').is_some());
        assert!(request(b"1:2").hex::<2>(b':').is_none());
        assert!(request(b"1,2,").hex::<2>(b':').is_none());
        assert!(request(b",2").hex::<2>(b':').is_none());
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
