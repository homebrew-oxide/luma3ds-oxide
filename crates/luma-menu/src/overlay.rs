// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2022 Aurora Wright, TuxSH
//! Takes the bottom screen from the running program and gives it back.

use core::cell::Cell;
use core::ops::{Deref, DerefMut};
use core::sync::atomic::{AtomicBool, Ordering::*};

use ctru_services::hid::{Hid, Keys};
use ctru_sys::sync::{Mutex, MutexGuard};
use ctru_sys::{Horizon, Result, svc};
use luma_abi::svc::RosalinaState;

use crate::canvas::Canvas;
use crate::display::{self, BOTTOM};
use crate::memory::SystemMemory;
use crate::{input, system};

/// [`image`] as the display sees it.
#[doc(alias = "FB_BOTTOM_VRAM_PA")]
const IMAGE_PHYSICAL_ADDRESS: u32 = 0x1848_F000;
#[doc(alias = "FB_BOTTOM_SIZE")]
const IMAGE_SIZE: u32 = size_of::<Canvas>() as u32;

/// Where [`SystemMemory`] for images goes. Images outside of the video memory are no option, they
/// do not work while the HOME menu runs.
const CACHE_ADDRESS: u32 = 0x0D00_0000;

const IMAGE_STRIDE: u32 = 240 * 2;
const FORMAT_MASK: u32 = 7;
const FORMAT_RGB565: u32 = 2;
/// Marks images in the video memory.
const FORMAT_VIDEO_MEMORY: u32 = 3 << 8;

const PROGRAMS: RosalinaState = RosalinaState::LOCK_APPLICATIONS.union(RosalinaState::LOCK_GSP);

pub(crate) struct State {
    overlays: u32,
    program_image: Option<ProgramImage>,
    pub(crate) hid: Option<Hid<Horizon>>,
}

/// What the bottom screen showed before.
struct ProgramImage {
    content: SystemMemory,
    address_1: u32,
    address_2: u32,
    format: u32,
    stride: u32,
    fill_color: u32,
}

static STATE: Mutex<State> = Mutex::new(State {
    overlays: 0,
    program_image: None,
    hid: None,
});

static CLOSE_REQUEST: AtomicBool = AtomicBool::new(false);

pub(crate) fn state() -> MutexGuard<'static, State> {
    STATE.lock()
}

/// Asks the menu to close once the running entry returns.
#[doc(alias = "menuRequestClose")]
pub fn request_close() {
    CLOSE_REQUEST.store(true, Release);
}

pub(crate) fn is_close_requested() -> bool {
    CLOSE_REQUEST.load(Acquire)
}

pub(crate) fn clear_close_request() {
    CLOSE_REQUEST.store(false, Release);
}

/// The bottom screen, taken from the program. The program stands still until the drop.
///
/// There can be several at a time, for example when a system module fails while the menu is open.
/// They share the screen.
#[derive(Debug)]
pub struct Overlay {
    is_open: Cell<bool>,
}

impl Overlay {
    /// `None` if menus have to stay closed right now, or if there is no memory for the image of the
    /// program.
    #[doc(alias = "menuEnter")]
    pub fn open() -> Option<Self> {
        let mut state = state();
        if system::should_close() {
            return None;
        }
        if state.overlays == 0 {
            clear_close_request();
            system::toggle_state(PROGRAMS);
            svc::sleep_thread(500_000);
            if state.show().is_err() {
                system::toggle_state(PROGRAMS);
                svc::sleep_thread(500_000);
                return None;
            }
        }
        state.overlays += 1;
        Some(Self {
            is_open: Cell::new(true),
        })
    }

    /// Reserves the screen for the calling thread. Threads that wait for input lock it as well, for
    /// a moment.
    ///
    /// # Panics
    ///
    /// After [`Self::close`].
    #[doc(alias("Draw_Lock", "Draw_Unlock"))]
    pub fn lock(&self) -> Screen<'_> {
        assert!(self.is_open.get());
        Screen {
            state: state(),
            _overlay: self,
        }
    }

    /// Shows what `draw` draws on top of what is there.
    pub fn draw(&self, draw: impl FnOnce(&mut Canvas)) {
        let mut screen = self.lock();
        draw(&mut screen);
        screen.flush();
    }

    /// Clears the screen.
    pub fn clear(&self) {
        self.draw(Canvas::clear);
    }

    /// Shows what `draw` draws until B is pressed. Other keys make it draw again.
    pub fn show(&self, mut draw: impl FnMut(&mut Canvas)) {
        loop {
            self.draw(&mut draw);
            if input::wait().contains(Keys::B) || system::should_close() {
                return;
            }
        }
    }

    /// Gives the screen back before the drop. A menu that uses this overlay closes.
    #[doc(alias = "menuLeave")]
    pub fn close(&self) {
        if !self.is_open.replace(false) {
            return;
        }
        svc::sleep_thread(50_000_000);
        let mut state = state();
        state.overlays -= 1;
        if state.overlays == 0 {
            state.hide();
            system::toggle_state(PROGRAMS);
        }
    }

    /// Without a program to take the screen from.
    #[cfg(test)]
    pub(crate) const fn for_test() -> Self {
        Self {
            is_open: Cell::new(true),
        }
    }

    pub(crate) fn is_open(&self) -> bool {
        self.is_open.get()
    }
}

impl Drop for Overlay {
    fn drop(&mut self) {
        self.close();
    }
}

/// The screen while one thread draws to it.
pub struct Screen<'a> {
    pub(crate) state: MutexGuard<'static, State>,
    _overlay: &'a Overlay,
}

impl Screen<'_> {
    /// Makes sure that the display shows what was drawn.
    #[doc(alias = "Draw_FlushFramebuffer")]
    pub fn flush(&self) {
        flush_image();
    }

    /// Shows the image of the program for as long as `task` runs. [`allocate`] works meanwhile. The
    /// overlay is empty afterwards.
    pub(crate) fn with_program_image<T>(&mut self, task: impl FnOnce(&mut State) -> T) -> T {
        self.state.hide();
        luma_svc::flush_data_cache();
        let result = task(&mut self.state);
        luma_svc::flush_data_cache();
        // Without the memory there is no way to go on. It was free a moment ago.
        luma_module::require(self.state.show());
        result
    }
}

impl Deref for Screen<'_> {
    type Target = Canvas;

    fn deref(&self) -> &Canvas {
        // SAFETY: see `image`. The lock keeps others from changing it.
        #[allow(unsafe_code)]
        unsafe {
            &*image()
        }
    }
}

impl DerefMut for Screen<'_> {
    fn deref_mut(&mut self) -> &mut Canvas {
        // SAFETY: see `image`. The lock keeps others from using it.
        #[allow(unsafe_code)]
        unsafe {
            &mut *image()
        }
    }
}

#[cfg(not(test))]
use hardware::{flush_image, image};

#[cfg(test)]
use crate::testing::{flush_image, image};

#[cfg(not(test))]
mod hardware {
    use core::ptr;

    use ctru_sys::{RawHandle, svc};

    use super::IMAGE_SIZE;
    use crate::canvas::Canvas;

    /// Part of the video memory that the overlay draws to, as this process sees it. The program
    /// that owns it gets its content back.
    #[doc(alias = "FB_BOTTOM_VRAM_ADDR")]
    const IMAGE_ADDRESS: u32 = 0x1F48_F000;

    /// The image of the overlay. The video memory is mapped as long as this process runs, and it
    /// holds no other data of Rosalina. The programs that use this part do not run while an
    /// overlay is open.
    pub(super) fn image() -> *mut Canvas {
        ptr::with_exposed_provenance_mut(IMAGE_ADDRESS as usize)
    }

    pub(super) fn flush_image() {
        let own = RawHandle::CURRENT_PROCESS;
        let _ = svc::flush_process_data_cache(own, IMAGE_ADDRESS, IMAGE_SIZE);
    }
}

impl State {
    #[doc(alias("Draw_SetupFramebuffer", "Draw_AllocateFramebufferCache"))]
    fn show(&mut self) -> Result {
        let mut content = allocate(IMAGE_SIZE)?;
        display::wait_until_idle();
        flush_image();
        let format = BOTTOM.format.read();
        copy_image(&mut content, Direction::Save);
        flush_image();
        self.program_image = Some(ProgramImage {
            content,
            address_1: BOTTOM.address_1.read(),
            address_2: BOTTOM.address_2.read(),
            format,
            stride: BOTTOM.stride.read(),
            fill_color: BOTTOM.fill_color.read(),
        });

        BOTTOM.address_1.write(IMAGE_PHYSICAL_ADDRESS);
        BOTTOM.address_2.write(IMAGE_PHYSICAL_ADDRESS);
        BOTTOM
            .format
            .write(format & !FORMAT_MASK | FORMAT_RGB565 | FORMAT_VIDEO_MEMORY);
        BOTTOM.stride.write(IMAGE_STRIDE);
        BOTTOM.fill_color.write(0);
        Ok(())
    }

    #[doc(alias("Draw_RestoreFramebuffer", "Draw_FreeFramebufferCache"))]
    fn hide(&mut self) {
        if let Some(mut image) = self.program_image.take() {
            copy_image(&mut image.content, Direction::Restore);
            flush_image();
            BOTTOM.fill_color.write(image.fill_color);
            BOTTOM.address_1.write(image.address_1);
            BOTTOM.address_2.write(image.address_2);
            BOTTOM.format.write(image.format);
            BOTTOM.stride.write(image.stride);
        }
    }
}

enum Direction {
    /// Also clears the image.
    Save,
    Restore,
}

fn copy_image(content: &mut SystemMemory, direction: Direction) {
    // SAFETY: see `image`. The caller has the lock.
    #[allow(unsafe_code)]
    let image = unsafe { &mut *image() };
    let content = bytemuck::cast_slice_mut(&mut content.as_mut_slice()[..IMAGE_SIZE as usize]);
    match direction {
        Direction::Save => {
            content.copy_from_slice(image.pixels());
            image.clear();
        }
        Direction::Restore => image.pixels_mut().copy_from_slice(content),
    }
}

/// Memory for an image. Only one can exist.
#[doc(alias = "Draw_AllocateFramebufferCacheForScreenshot")]
#[doc(alias("Draw_GetFramebufferCache", "Draw_GetFramebufferCacheSize"))]
pub(crate) fn allocate(size: u32) -> Result<SystemMemory> {
    SystemMemory::allocate(CACHE_ADDRESS, size)
}
