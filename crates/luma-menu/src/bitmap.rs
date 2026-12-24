// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2021 Aurora Wright, TuxSH
//! Turns images of the frame buffers into BMP files.
#![allow(unsafe_code)]

/// Size of [`header`].
pub(crate) const HEADER_SIZE: usize = 0x40;
/// Bytes of a pixel in the file.
pub(crate) const PIXEL_SIZE: usize = 3;
/// Pixels in a line of the frame buffer, which are the lines of the file.
pub(crate) const LINES: u32 = 240;

/// The start of a file with 24 bits per pixel. The first line of the image is the lowest.
#[doc(alias = "Draw_CreateBitmapHeader")]
pub(crate) fn header(width: u32, height: u32) -> [u8; HEADER_SIZE] {
    const PIXELS_PER_METER: u32 = 2834;

    let mut header = [0; HEADER_SIZE];
    let mut put = |offset: usize, value: u32| {
        header[offset..][..4].copy_from_slice(&value.to_le_bytes());
    };
    let size = PIXEL_SIZE as u32 * width * height;
    put(0x02, HEADER_SIZE as u32 + size);
    put(0x0A, HEADER_SIZE as u32);
    // Size of the second part of the header, one plane, 24 bits.
    put(0x0E, 40);
    put(0x12, width);
    put(0x16, height);
    put(0x1A, 24 << 16 | 1);
    put(0x22, size);
    put(0x26, PIXELS_PER_METER);
    put(0x2A, PIXELS_PER_METER);
    header[..2].copy_from_slice(b"BM");
    header
}

/// Formats of the frame buffers, with the values of the GPU.
#[doc(alias = "GSPGPU_FramebufferFormat")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PixelFormat {
    Rgba8,
    Bgr8,
    Rgb565,
    Rgb5A1,
    Rgba4,
}

impl PixelFormat {
    /// `None` for values without a meaning.
    pub const fn from_register(value: u32) -> Option<Self> {
        Some(match value & 7 {
            0 => Self::Rgba8,
            1 => Self::Bgr8,
            2 => Self::Rgb565,
            3 => Self::Rgb5A1,
            4 => Self::Rgba4,
            _ => return None,
        })
    }

    pub const fn size(self) -> usize {
        match self {
            Self::Rgba8 => 4,
            Self::Bgr8 => 3,
            Self::Rgb565 | Self::Rgb5A1 | Self::Rgba4 => 2,
        }
    }

    /// # Safety
    ///
    /// `pixel` must be readable for [`Self::size`] bytes.
    #[doc(alias = "Draw_ConvertPixelToBGR8")]
    #[inline(always)]
    unsafe fn read_bgr(self, pixel: *const u8) -> [u8; PIXEL_SIZE] {
        // The high bits fill the low ones, so that white stays white.
        let five = |value: u16| ((value & 0x1F) << 3 | (value & 0x1F) >> 2) as u8;
        let six = |value: u16| ((value & 0x3F) << 2 | (value & 0x3F) >> 4) as u8;
        let four = |value: u16| ((value & 0xF) << 4 | value & 0xF) as u8;
        // SAFETY: forwarded to the caller.
        let byte = |index| unsafe { pixel.wrapping_add(index).read() };
        let half = || u16::from_le_bytes([byte(0), byte(1)]);
        match self {
            Self::Rgba8 => [byte(1), byte(2), byte(3)],
            Self::Bgr8 => [byte(0), byte(1), byte(2)],
            Self::Rgb565 => {
                let pixel = half();
                [five(pixel), six(pixel >> 5), five(pixel >> 11)]
            }
            Self::Rgb5A1 => {
                let pixel = half();
                [five(pixel >> 1), five(pixel >> 6), five(pixel >> 11)]
            }
            Self::Rgba4 => {
                let pixel = half();
                [four(pixel >> 4), four(pixel >> 8), four(pixel >> 12)]
            }
        }
    }
}

/// Some lines of an image to convert.
///
/// The frame buffers hold the image in columns, each from the bottom up.
#[doc(alias = "FrameBufferConvertArgs")]
#[repr(C)]
pub(crate) struct Lines {
    pub image: *const u8,
    /// Bytes from one column to the next.
    pub stride: usize,
    pub format: PixelFormat,
    /// Number of columns.
    pub width: usize,
    pub first: usize,
    pub count: usize,
    /// How often each line appears in the file.
    pub repeat: usize,
    pub output: *mut u8,
}

impl Lines {
    /// How many bytes from `image` on [`Self::convert`] reads at most.
    pub const fn image_size(&self) -> Option<usize> {
        let Some(columns) = (self.width - 1).checked_mul(self.stride) else {
            return None;
        };
        columns.checked_add((self.first + self.count) * self.format.size())
    }

    pub const fn output_size(&self) -> usize {
        self.width * self.count * self.repeat * PIXEL_SIZE
    }

    /// Runs in supervisor mode as well, so it must neither panic nor use the FPU.
    ///
    /// # Safety
    ///
    /// `image` must be readable for [`Self::image_size`] bytes, and `output` writable for
    /// [`Self::output_size`] bytes.
    #[doc(alias = "Draw_ConvertFrameBufferLinesKernel")]
    pub unsafe fn convert(&self) {
        let mut output = self.output;
        for line in self.first..self.first.wrapping_add(self.count) {
            for _ in 0..self.repeat {
                let mut pixel = self
                    .image
                    .wrapping_add(line.wrapping_mul(self.format.size()));
                for _ in 0..self.width {
                    // SAFETY: the caller promises both ranges.
                    unsafe {
                        let [blue, green, red] = self.format.read_bgr(pixel);
                        output.write(blue);
                        output.wrapping_add(1).write(green);
                        output.wrapping_add(2).write(red);
                    }
                    output = output.wrapping_add(PIXEL_SIZE);
                    pixel = pixel.wrapping_add(self.stride);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    extern crate std;

    use std::vec;
    use std::vec::Vec;

    use super::*;

    fn convert(image: &[u8], format: PixelFormat, width: usize, lines: [usize; 3]) -> Vec<u8> {
        let [first, count, repeat] = lines;
        let mut lines = Lines {
            image: image.as_ptr(),
            stride: image.len() / width,
            format,
            width,
            first,
            count,
            repeat,
            output: core::ptr::null_mut(),
        };
        let mut output = vec![0; lines.output_size()];
        lines.output = output.as_mut_ptr();
        assert!(lines.image_size().unwrap() <= image.len());
        // SAFETY: the image is large enough and the output has the right size.
        unsafe { lines.convert() };
        output
    }

    #[test]
    fn header_matches_upstream() {
        let mut expected = [0; HEADER_SIZE];
        expected[..54].copy_from_slice(&[
            0x42, 0x4D, 0x40, 0x65, 0x04, 0x00, 0, 0, 0, 0, 0x40, 0, 0, 0, 0x28, 0, 0, 0, 0x90,
            0x01, 0, 0, 0xF0, 0, 0, 0, 1, 0, 0x18, 0, 0, 0, 0, 0, 0x00, 0x65, 0x04, 0x00, 0x12,
            0x0B, 0, 0, 0x12, 0x0B, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        ]);
        assert_eq!(header(400, 240), expected);
    }

    #[test]
    fn converts_all_formats() {
        let one = |format, pixel: &[u8]| convert(pixel, format, 1, [0, 1, 1]);
        let from_16 = |format, pixel: u16| one(format, &pixel.to_le_bytes());
        assert_eq!(one(PixelFormat::Rgba8, &[1, 2, 3, 4]), [2, 3, 4]);
        assert_eq!(one(PixelFormat::Bgr8, &[1, 2, 3]), [1, 2, 3]);
        assert_eq!(from_16(PixelFormat::Rgb565, 0x8430), [0x84, 0x86, 0x84]);
        assert_eq!(from_16(PixelFormat::Rgb5A1, 0x8421), [0x84, 0x84, 0x84]);
        assert_eq!(from_16(PixelFormat::Rgba4, 0x123F), [0x33, 0x22, 0x11]);
    }

    #[test]
    fn turns_columns_into_lines() {
        // Two columns with three pixels each.
        let image: Vec<u8> = (0..18).collect();
        let output = convert(&image, PixelFormat::Bgr8, 2, [1, 2, 1]);
        assert_eq!(output, [3, 4, 5, 12, 13, 14, 6, 7, 8, 15, 16, 17]);
        let output = convert(&image, PixelFormat::Bgr8, 2, [2, 1, 2]);
        assert_eq!(output, [6, 7, 8, 15, 16, 17, 6, 7, 8, 15, 16, 17]);
    }
}
