// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2020 Aurora Wright, TuxSH
//! The screens of the console.
#![allow(unsafe_code)]

use core::sync::atomic::{Ordering, compiler_fence};

use luma_abi::arm11::{FRAMEBUFFERS, OPERATION_ADDRESS, Operation, PARAMETERS_ADDRESS};
use luma_arm9_hw::i2c::Device;
use luma_arm9_hw::{power, timer};
use luma_mmio::Reg;

use crate::screens::{Chip, Panel, Request};
use crate::text::FRAME_SIZE;

// SAFETY: the word of the helper on the ARM11. It ignores values that are no request.
const OPERATION: Reg<u32> = unsafe { Reg::new(OPERATION_ADDRESS as usize) };

/// The screens, through the helper on the ARM11.
#[derive(Debug)]
pub struct Console(());

impl Console {
    /// # Safety
    ///
    /// Only one may exist, because it hands out the only references to the frames and to the
    /// parameters of the helper. The helper must run, and nothing else may use the memory at
    /// [`FRAMEBUFFERS`] while this exists.
    pub const unsafe fn new() -> Self {
        Self(())
    }
}

fn wait_for_helper() {
    while OPERATION.read() != Operation::Ready as u32 {}
}

fn pass<T: Copy>(value: T) {
    // SAFETY: the parameters have 0x1000 bytes, more than every request needs, and are aligned.
    // The helper does not read them while it is ready.
    unsafe {
        core::ptr::without_provenance_mut::<T>(PARAMETERS_ADDRESS as usize).write_volatile(value)
    }
}

impl Panel for Console {
    fn request(&mut self, request: Request) {
        wait_for_helper();
        let operation = match request {
            Request::InitScreens(arguments) => {
                pass(arguments);
                Operation::InitScreens
            }
            Request::SetupFramebuffers(frames) => {
                pass(frames);
                Operation::SetupFramebuffers
            }
            Request::ClearScreens(frame) => {
                pass(frame);
                Operation::ClearScreens
            }
            Request::SwapFramebuffers(alternate) => {
                pass(u8::from(alternate));
                Operation::SwapFramebuffers
            }
            Request::UpdateBrightness(level) => {
                pass(level);
                Operation::UpdateBrightness
            }
            Request::DeinitScreens => Operation::DeinitScreens,
            Request::ZeroFillBacklightRegisters => Operation::ZeroFillBacklightRegisters,
            Request::PrepareForFirmlaunch => Operation::PrepareForFirmlaunch,
        };
        // The frames are written before the helper may show them.
        compiler_fence(Ordering::Release);
        OPERATION.write(operation as u32);
        wait_for_helper();
        compiler_fence(Ordering::Acquire);
    }

    fn write_register(&mut self, chip: Chip, register: u8, value: u8) {
        let device = match chip {
            Chip::Mcu => Device::MCU,
            Chip::LcdTop => Device::LCD_TOP,
            Chip::LcdBottom => Device::LCD_BOTTOM,
        };
        // Luma3DS goes on without an answer too. There is no way to report it without a screen.
        let _ = device.write_register(register, value);
    }

    fn wait(&mut self, milliseconds: u32) {
        timer::wait_milliseconds(milliseconds);
    }

    fn is_powered(&mut self) -> bool {
        power::are_screens_on()
    }

    fn frame(&mut self, alternate: bool) -> &mut [u8; FRAME_SIZE] {
        let address = FRAMEBUFFERS[usize::from(alternate)].top_left as usize;
        // SAFETY: `new` gives this value the only use of the frames, and the borrow of `self` keeps
        // two references apart. The video memory holds any bytes.
        unsafe { &mut *core::ptr::with_exposed_provenance_mut(address) }
    }
}
