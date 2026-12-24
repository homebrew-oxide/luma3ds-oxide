// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2022 Aurora Wright, TuxSH
//! Saves what the program shows on both screens.

use core::fmt::Display;

use ctru_sys::os::{self, SYSCLOCK_ARM11};
use ctru_sys::result::{level, module, summary};
use ctru_sys::svc::{self, MemoryRegion};
use ctru_sys::{Result, ResultCode, result};

use crate::bitmap::{self, HEADER_SIZE, LINES, Lines, PIXEL_SIZE, PixelFormat};
use crate::canvas::Color;
use crate::display::Panel;
use crate::files::{self, LumaFile};
use crate::format::{CalendarTime, DateTime};
use crate::menu::Item;
use crate::overlay::{self, Overlay};
use crate::system;

pub const ITEM: Item = Item::run("Take screenshot", take);

const OUT_OF_MEMORY: ResultCode = ResultCode::new(
    level::PERMANENT,
    summary::OUTOFRESOURCE,
    module::APPLICATION,
    result::description::OUT_OF_MEMORY,
);

/// Ticks of the system clock.
#[derive(Clone, Copy, Debug, Default)]
struct Times {
    converting: u64,
    writing: u64,
}

const fn milliseconds(ticks: u64) -> u32 {
    (1000 * ticks / SYSCLOCK_ARM11 as u64) as u32
}

#[doc(alias = "RosalinaMenu_TakeScreenshot")]
fn take(overlay: &Overlay) {
    let mut times = Times::default();
    let result = overlay.lock().with_program_image(|_| save_all(&mut times));
    overlay.show(|screen| {
        screen.print(10, 10, Color::TITLE, "Screenshot");
        match result {
            Err(error) => {
                let code = error.0;
                let text = format_args!("Operation failed (0x{code:08x}).");
                screen.print(10, 30, Color::WHITE, text)
            }
            Ok(()) => {
                let y = screen.print(10, 30, Color::WHITE, "Operation succeeded.\n\n");
                let (converting, writing) =
                    (milliseconds(times.converting), milliseconds(times.writing));
                let text = format_args!(
                    "Time spent converting:    {converting:5}ms\n\
                     Time spent writing files: {writing:5}ms\n"
                );
                screen.print(10, y, Color::WHITE, text)
            }
        };
    });
}

fn save_all(times: &mut Times) -> Result {
    let top = Image::current(Panel::Top, Eye::Left);
    let bottom = Image::current(Panel::Bottom, Eye::Left);
    let right = Image::current(Panel::Top, Eye::Right);

    // If this fails, creating the first file fails as well.
    let _ = files::create_folders(&[c"/luma/screenshots"]);
    let time = DateTime {
        time: CalendarTime::new(os::time()),
        is_file_name: true,
    };
    let mut save = |image: &Image, name: &str| {
        image.save(format_args!("/luma/screenshots/{time}_{name}.bmp"), times)
    };
    save(&top, "top")?;
    save(&bottom, "bot")?;
    if is_3d(Panel::Top.registers().format.read()) && top.address != right.address {
        save(&right, "top_right")?;
    }
    Ok(())
}

/// Whether the top screen gets an image for each eye, from its format register.
const fn is_3d(format: u32) -> bool {
    format & 1 << 5 != 0
}

const fn top_width(format: u32) -> u32 {
    let is_normal_2d = format & 1 << 6 != 0;
    if is_3d(format) || is_normal_2d {
        400
    } else {
        800
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Eye {
    Left,
    Right,
}

/// An image that a program shows.
struct Image {
    /// Physical address.
    address: u32,
    format: Option<PixelFormat>,
    stride: u32,
    width: u32,
}

impl Image {
    #[doc(alias("Draw_GetCurrentFramebufferAddress", "Draw_GetCurrentScreenInfo"))]
    fn current(panel: Panel, eye: Eye) -> Self {
        let registers = panel.registers();
        // Both screens change their image at the same time.
        let is_second = Panel::Bottom.registers().select.read() & 1 != 0;
        let address = match (eye, is_second) {
            (Eye::Left, false) => registers.address_1,
            (Eye::Left, true) => registers.address_2,
            (Eye::Right, false) => registers.right_address_1,
            (Eye::Right, true) => registers.right_address_2,
        };
        let format = registers.format.read();
        Self {
            address: address.read(),
            format: PixelFormat::from_register(format),
            stride: registers.stride.read(),
            width: match panel {
                Panel::Bottom => 320,
                Panel::Top => top_width(format),
            },
        }
    }

    #[doc(alias = "RosalinaMenu_WriteScreenshot")]
    fn save(&self, path: impl Display, times: &mut Times) -> Result {
        let mut file = LumaFile::create(path)?;
        let layout = Layout::new(self.width);
        // There may be less memory than the image needs.
        let free = os::memory_region_free(MemoryRegion::System)?;
        let mut memory = overlay::allocate((layout.line_size * LINES).min(free))?;
        let mut before = svc::system_tick();
        let mut elapsed = || {
            let now = svc::system_tick();
            now - core::mem::replace(&mut before, now)
        };
        layout.write(
            memory.as_mut_slice(),
            |output, first, count| self.convert(output, first, count, layout.repeat),
            |data| {
                times.converting += elapsed();
                file.write(data)?;
                times.writing += elapsed();
                Ok(())
            },
        )?;
        file.close()
    }

    /// Writes `count` lines from `first` on. Images that are not in memory become black.
    #[doc(alias = "Draw_ConvertFrameBufferLines")]
    fn convert(&self, output: &mut [u8], first: u32, count: u32, repeat: u32) {
        let lines = self.format.map(|format| Lines {
            image: core::ptr::with_exposed_provenance(kernel_address(self.address) as usize),
            stride: self.stride as usize,
            format,
            width: self.width as usize,
            first: first as usize,
            count: count as usize,
            repeat: repeat as usize,
            output: output.as_mut_ptr(),
        });
        let lines = lines.filter(|lines| {
            let size = lines.image_size().and_then(|size| u32::try_from(size).ok());
            size.is_some_and(|size| is_image_memory(self.address, size))
                && lines.output_size() == output.len()
        });
        let Some(lines) = lines else {
            output.fill(0);
            return;
        };

        /// # Safety
        ///
        /// `lines` must be the address of [`Lines`] that are ready to convert.
        #[allow(unsafe_code)]
        unsafe extern "C" fn convert(lines: u32, _: u32, _: u32) -> u32 {
            let lines = core::ptr::with_exposed_provenance::<Lines>(lines as usize);
            // SAFETY: the caller passes the address of `Lines` with valid ranges.
            unsafe { (*lines).convert() };
            0
        }
        let argument = (&raw const lines).expose_provenance() as u32;
        // SAFETY: the function stays inside of its ranges, neither panics nor uses the FPU, and
        // needs little of the stack. Only the kernel can read all images through its cache.
        #[allow(unsafe_code)]
        unsafe {
            luma_svc::run_in_kernel(convert, [argument, 0, 0]);
        }
    }
}

/// How an image becomes a file.
#[derive(Clone, Copy)]
struct Layout {
    width: u32,
    /// How often each line appears. Pixels are half as wide if there are 800 of them.
    repeat: u32,
    /// Bytes in the file for one line of the image.
    line_size: u32,
}

impl Layout {
    const fn new(width: u32) -> Self {
        let repeat = if width > 400 { 2 } else { 1 };
        Self {
            width,
            repeat,
            line_size: PIXEL_SIZE as u32 * width * repeat,
        }
    }

    /// Gives the file to `write`, in as many parts as `memory` needs. `convert` fills a part from
    /// its first line and number of lines.
    fn write(
        self,
        memory: &mut [u8],
        mut convert: impl FnMut(&mut [u8], u32, u32),
        mut write: impl FnMut(&[u8]) -> Result,
    ) -> Result {
        let header = bitmap::header(self.width, LINES * self.repeat);
        memory[..HEADER_SIZE].copy_from_slice(&header);
        let mut start = HEADER_SIZE;
        let mut first = 0;
        while first < LINES {
            let room = (memory.len() - start) as u32 / self.line_size;
            let count = room.min(LINES - first);
            if count == 0 {
                return Err(OUT_OF_MEMORY);
            }
            let end = start + (self.line_size * count) as usize;
            convert(&mut memory[start..end], first, count);
            write(&memory[..end])?;
            first += count;
            start = 0;
        }
        Ok(())
    }
}

/// Address at which the kernel has the physical memory mapped.
#[doc(alias = "KERNPA2VA")]
fn kernel_address(physical: u32) -> u32 {
    let offset = if os::kernel_version().minor() < 44 {
        0xD000_0000
    } else {
        0xC000_0000
    };
    physical.wrapping_add(offset)
}

/// Whether the range lies in one of the memories that can hold an image.
fn is_image_memory(address: u32, size: u32) -> bool {
    let fcram_size = if system::get().is_new_3ds {
        os::FCRAM_SIZE
    } else {
        os::OLD_FCRAM_SIZE
    };
    let regions = [
        (os::VRAM_PADDR, os::VRAM_SIZE),
        (os::FCRAM_PADDR, fcram_size),
    ];
    regions.iter().any(|&(start, region_size)| {
        address
            .checked_sub(start)
            .and_then(|offset| offset.checked_add(size))
            .is_some_and(|end| end <= region_size)
    })
}

#[cfg(test)]
mod tests {
    extern crate std;

    use std::vec;
    use std::vec::Vec;

    use super::*;

    const FORMATS: [PixelFormat; 5] = [
        PixelFormat::Rgba8,
        PixelFormat::Bgr8,
        PixelFormat::Rgb565,
        PixelFormat::Rgb5A1,
        PixelFormat::Rgba4,
    ];

    /// FNV-1a hash of the file.
    #[allow(unsafe_code)]
    fn save(image: &[u8], format: PixelFormat, width: u32, memory_size: usize) -> Result<u32> {
        let layout = Layout::new(width);
        let mut hash = 0x811C_9DC5;
        layout.write(
            &mut vec![0; memory_size],
            |output, first, count| {
                let lines = Lines {
                    image: image.as_ptr(),
                    stride: LINES as usize * format.size() + 16,
                    format,
                    width: width as usize,
                    first: first as usize,
                    count: count as usize,
                    repeat: layout.repeat as usize,
                    output: output.as_mut_ptr(),
                };
                assert!(lines.image_size().unwrap() <= image.len());
                assert_eq!(lines.output_size(), output.len());
                // SAFETY: both ranges have just been checked.
                unsafe { lines.convert() };
            },
            |data| {
                for &byte in data {
                    hash = (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193);
                }
                Ok(())
            },
        )?;
        Ok(hash)
    }

    /// The expected values come from the C code, with the same images.
    #[test]
    fn files_match_the_original() {
        let mut state = 1u32;
        let image: Vec<u8> = (0..800 * (LINES as usize * 4 + 16))
            .map(|_| {
                state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                (state >> 16) as u8
            })
            .collect();
        for (width, expected) in [
            (
                320,
                [
                    0xFA7A_09FE,
                    0x2D45_1064,
                    0xF2E7_6095,
                    0x68B0_9CC9,
                    0x6404_C698,
                ],
            ),
            (
                400,
                [
                    0x08F7_5635,
                    0x22EC_1B1F,
                    0x9998_3BD3,
                    0xBBE5_3CA0,
                    0x573B_24D3,
                ],
            ),
            (
                800,
                [
                    0x3EE9_7873,
                    0x5783_F033,
                    0xA830_2BCB,
                    0x9AB6_E5DF,
                    0x49B7_DE73,
                ],
            ),
        ] {
            let size = (Layout::new(width).line_size * LINES) as usize;
            for (format, hash) in FORMATS.into_iter().zip(expected) {
                for memory_size in [size.next_multiple_of(0x1000), size / 3, 0x3000] {
                    assert_eq!(save(&image, format, width, memory_size), Ok(hash));
                }
            }
        }
        let too_small = save(&image, PixelFormat::Rgba8, 400, 0x400);
        assert_eq!(too_small, Err(OUT_OF_MEMORY));
    }

    #[test]
    fn width_depends_on_the_mode() {
        let modes = [0, 1 << 5, 1 << 6, 1 << 5 | 1 << 6];
        assert_eq!(modes.map(top_width), [800, 400, 400, 400]);
        assert_eq!(modes.map(is_3d), [false, true, false, true]);
    }
}
