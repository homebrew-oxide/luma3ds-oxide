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
    let result = overlay.lock().with_program_image(|| save_all(&mut times));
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

    files::create_folders(&[c"/luma/screenshots"])?;
    let time = DateTime {
        time: CalendarTime::new(os::time()),
        is_file_name: true,
    };
    let mut save = |image: &Image, name: &str| {
        image.save(format_args!("/luma/screenshots/{time}_{name}.bmp"), times)
    };
    save(&top, "top")?;
    save(&bottom, "bot")?;
    if Image::is_3d() && top.address != right.address {
        save(&right, "top_right")?;
    }
    Ok(())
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
    /// Whether the top screen gets an image for each eye.
    fn is_3d() -> bool {
        Panel::Top.registers().format.read() & 1 << 5 != 0
    }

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
        let is_normal_2d = format & 1 << 6 != 0;
        Self {
            address: address.read(),
            format: PixelFormat::from_register(format),
            stride: registers.stride.read(),
            width: match panel {
                Panel::Bottom => 320,
                Panel::Top if Self::is_3d() || is_normal_2d => 400,
                Panel::Top => 800,
            },
        }
    }

    #[doc(alias = "RosalinaMenu_WriteScreenshot")]
    fn save(&self, path: impl Display, times: &mut Times) -> Result {
        let mut file = LumaFile::create(path)?;
        // Pixels are half as wide with 800 of them, so each line appears twice.
        let repeat = if self.width > 400 { 2 } else { 1 };
        let height = LINES * repeat;
        let line_size = PIXEL_SIZE as u32 * self.width * repeat;

        // There may be less memory than the image needs.
        let free = os::memory_region_free(MemoryRegion::System)?;
        let mut memory = overlay::allocate((line_size * LINES).min(free))?;
        let memory = memory.as_mut_slice();
        memory[..HEADER_SIZE].copy_from_slice(&bitmap::header(self.width, height));

        let mut start = HEADER_SIZE;
        let mut first = 0;
        while first < LINES {
            let before = svc::system_tick();
            let room = (memory.len() - start) as u32 / line_size;
            let count = room.min(LINES - first);
            if count == 0 {
                return Err(OUT_OF_MEMORY);
            }
            let end = start + (line_size * count) as usize;
            self.convert(&mut memory[start..end], first, count, repeat);

            let converted = svc::system_tick();
            times.converting += converted - before;
            file.write(&memory[..end])?;
            times.writing += svc::system_tick() - converted;

            first += count;
            start = 0;
        }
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
