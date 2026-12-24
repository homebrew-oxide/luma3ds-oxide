// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2020 Aurora Wright, TuxSH
//! Screen setup, after code by dark_samus, bil1s, Normmatt, delebile, tiniVi and others.

use luma_abi::arm11::{FRAMEBUFFERS, Framebuffers, InitScreens};

use crate::text::{self, FRAME_SIZE, SPACING_Y, Screen, color};

/// Backlight levels of the four brightness options, from the brightest.
const BRIGHTNESS: [u32; 4] = [0x5F, 0x4C, 0x39, 0x26];

/// What the helper on the ARM11 is asked to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Request {
    InitScreens(InitScreens),
    SetupFramebuffers([Framebuffers; 2]),
    ClearScreens(Framebuffers),
    SwapFramebuffers(bool),
    UpdateBrightness(u32),
    DeinitScreens,
    ZeroFillBacklightRegisters,
    PrepareForFirmlaunch,
}

/// I2C chip that has a part in the screen setup.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Chip {
    Mcu,
    LcdTop,
    LcdBottom,
}

/// The hardware behind [`Screens`].
pub trait Panel {
    /// Returns when the request is done.
    fn request(&mut self, request: Request);
    fn write_register(&mut self, chip: Chip, register: u8, value: u8);
    fn wait(&mut self, milliseconds: u32);
    /// Whether the graphics hardware is on.
    #[doc(alias = "ARESCREENSINITIALIZED")]
    fn is_powered(&mut self) -> bool;
    /// One of the two frames. The second one holds the splash screen.
    fn frame(&mut self, alternate: bool) -> &mut [u8; FRAME_SIZE];
}

#[derive(Debug)]
pub struct Screens<P> {
    panel: P,
    firmlaunch: bool,
    ready: bool,
    /// Value of the brightness option, from 0 for the brightest to 3.
    pub brightness: u32,
}

impl<P: Panel> Screens<P> {
    /// `firmlaunch` says that a firmware started this one, which leaves the screens in an unknown
    /// state.
    pub fn new(panel: P, firmlaunch: bool) -> Self {
        Self {
            panel,
            firmlaunch,
            ready: false,
            brightness: 0,
        }
    }

    pub fn panel(&mut self) -> &mut P {
        &mut self.panel
    }

    /// Whether [`Self::init`] ran. The console turns off with black screens then.
    #[doc(alias = "needToSetupScreens")]
    pub fn is_ready(&self) -> bool {
        self.ready
    }

    fn level(&self) -> u32 {
        BRIGHTNESS[self.brightness as usize & 3]
    }

    /// Turns the screens on if that has not happened yet, and shows an empty first frame.
    #[doc(alias = "initScreens")]
    pub fn init(&mut self) {
        if !self.ready {
            if !self.panel.is_powered() || self.firmlaunch {
                self.power_on();
            } else {
                self.set_brightness(self.brightness);
            }
            self.panel.request(Request::SetupFramebuffers(FRAMEBUFFERS));
            self.clear(true);
            self.ready = true;
        }
        self.clear(false);
        self.swap(false);
    }

    /// The controller of both screens must not have revision zero, which no retail unit has.
    fn power_on(&mut self) {
        self.panel.request(Request::InitScreens(InitScreens {
            brightness: self.level(),
            framebuffers: FRAMEBUFFERS,
        }));
        let panel = &mut self.panel;
        // Controller reset off, controller power on, clear the error flag.
        for (register, value) in [(0xFE, 0xAA), (0x01, 0x10), (0x60, 0x00)] {
            panel.write_register(Chip::LcdTop, register, value);
            panel.write_register(Chip::LcdBottom, register, value);
            panel.wait(5);
        }
        // LCD panel voltage on, then backlight voltage on.
        panel.write_register(Chip::Mcu, 0x22, 0x02);
        panel.wait(50);
        panel.write_register(Chip::Mcu, 0x22, 0x28);
        panel.wait(5);
    }

    #[doc(alias = "deinitScreens")]
    pub fn deinit(&mut self) {
        if self.panel.is_powered() {
            self.panel.request(Request::DeinitScreens);
        }
        // Backlight voltage off, then LCD panel voltage off.
        for value in [0x14, 0x01] {
            self.panel.write_register(Chip::Mcu, 0x22, value);
            self.panel.wait(50);
        }
    }

    #[doc(alias = "updateBrightness")]
    pub fn set_brightness(&mut self, option: u32) {
        self.brightness = option;
        self.panel.request(Request::UpdateBrightness(self.level()));
    }

    /// Shows the first or the second frame.
    #[doc(alias = "swapFramebuffers")]
    pub fn swap(&mut self, alternate: bool) {
        self.panel.request(Request::SwapFramebuffers(alternate));
    }

    #[doc(alias = "clearScreens")]
    pub fn clear(&mut self, alternate: bool) {
        let frame = FRAMEBUFFERS[usize::from(alternate)];
        self.panel.request(Request::ClearScreens(frame));
    }

    #[doc(alias = "zerofillN3dsAblRegisters")]
    pub fn zero_fill_backlight_registers(&mut self) {
        self.panel.request(Request::ZeroFillBacklightRegisters);
    }

    /// Moves the helper to where it waits for the ARM11 entry point of the next firmware.
    #[doc(alias = "prepareArm11ForFirmlaunch")]
    pub fn prepare_for_firmlaunch(&mut self) {
        self.panel.request(Request::PrepareForFirmlaunch);
    }

    /// The image of a screen in one of the frames.
    pub fn image(&mut self, screen: Screen, alternate: bool) -> &mut [u8] {
        &mut self.panel.frame(alternate)[screen.range()]
    }

    /// [`text::draw_character`] on the first frame.
    #[doc(alias = "drawCharacter")]
    pub fn draw_character(&mut self, screen: Screen, x: u32, y: u32, color: u32, character: u8) {
        let frame = self.panel.frame(false);
        text::draw_character(frame, screen, x, y, color, character);
    }

    /// [`text::draw_string`] on the first frame.
    #[doc(alias = "drawString")]
    pub fn draw_string(&mut self, screen: Screen, x: u32, y: u32, color: u32, text: &[u8]) -> u32 {
        let frame = self.panel.frame(false);
        text::draw_string(frame, screen, x, y, color, text)
    }

    /// Shows the screen of a fatal error. The program then waits for a button and turns off.
    #[doc(alias = "error")]
    pub fn show_error(&mut self, message: &[u8]) {
        self.init();
        self.draw_string(Screen::Top, 10, 10, color::RED, b"An error has occurred:");
        let y = self.draw_string(Screen::Top, 10, 30, color::WHITE, message);
        self.draw_string(
            Screen::Top,
            10,
            y.wrapping_add(2 * SPACING_Y),
            color::WHITE,
            b"Press any button to shutdown",
        );
    }
}
