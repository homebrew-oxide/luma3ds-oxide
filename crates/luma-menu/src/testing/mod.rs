// SPDX-License-Identifier: GPL-3.0-or-later
//! A screen and buttons for tests of whole pages.

extern crate std;

use core::cell::{Cell, RefCell, UnsafeCell};
use core::mem;
use std::boxed::Box;
use std::vec::Vec;
use std::{assert_eq, format, thread_local};

use ctru_services::hid::Keys;

use crate::canvas::Canvas;
use crate::overlay::Overlay;

thread_local! {
    static IMAGE: Box<UnsafeCell<Canvas>> = Box::default();
    static SHOWN: RefCell<Vec<u32>> = const { RefCell::new(Vec::new()) };
    /// Pressed and held keys of the scans to come.
    static INPUT: RefCell<Vec<(Keys, Keys)>> = const { RefCell::new(Vec::new()) };
    static SCANS: Cell<usize> = const { Cell::new(0) };
}

/// Runs `page` with the keys of `pages.txt` and B after them, and compares each image that it shows
/// with the one of the original.
///
/// A line of the file has a name, pressed and held keys, and checksums of the images. They come from
/// the C code, which ran with the same keys and services.
#[track_caller]
pub(crate) fn assert_page(name: &str, page: impl FnOnce(&Overlay)) {
    let mut lines = include_str!("pages.txt").lines();
    let line = lines.find_map(|line| line.strip_prefix(name)?.strip_prefix(' '));
    let (input, expected) = line.unwrap().split_once("| ").unwrap();

    let keys = |text| Keys::from_bits_retain(u32::from_str_radix(text, 16).unwrap());
    let input = input.split_whitespace().map(|text| {
        let (pressed, held) = text.split_once('/').unwrap_or((text, "0"));
        (keys(pressed), keys(held))
    });
    INPUT.set(input.collect());
    SCANS.set(0);
    SHOWN.take();
    let overlay = Overlay::for_test();
    overlay.clear();
    page(&overlay);
    // There is no program that gets the screen back.
    mem::forget(overlay);

    let shown = SHOWN.take();
    let mut shown: Vec<_> = shown.iter().map(|hash| format!("{hash:08x}")).collect();
    let mut expected: Vec<_> = expected.split_whitespace().collect();
    // Nobody can see how often the same image is shown.
    shown.dedup();
    expected.dedup();
    assert_eq!(shown, expected, "{name}");
}

/// FNV-1a hash of values with up to 32 bits.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Hash(pub u32);

impl Default for Hash {
    fn default() -> Self {
        Self(0x811C_9DC5)
    }
}

impl Hash {
    pub fn add(&mut self, value: impl Into<u32>) {
        self.0 = (self.0 ^ value.into()).wrapping_mul(0x0100_0193);
    }
}

pub(crate) fn image() -> *mut Canvas {
    IMAGE.with(|image| image.get())
}

/// Keeps the hash of the image.
#[allow(unsafe_code)]
pub(crate) fn flush_image() {
    // SAFETY: the image belongs to this thread, and nothing changes it during the call.
    let pixels = unsafe { (*image()).pixels() };
    let mut hash = Hash::default();
    pixels.iter().for_each(|&pixel| hash.add(pixel));
    SHOWN.with_borrow_mut(|shown| shown.push(hash.0));
}

pub(crate) fn wait_with(_: impl FnMut() -> Option<(Keys, Keys)>, _: Option<u32>) -> (Keys, Keys) {
    let scan = SCANS.replace(SCANS.get() + 1);
    let next = INPUT.with_borrow(|input| input.get(scan).copied());
    next.unwrap_or((Keys::B, Keys::empty()))
}
