// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2020 Aurora Wright, TuxSH
//! Clock made of the four timers.

use luma_mmio::Regs;

// SAFETY: the timers of the ARM9, which only count.
const VALUE: Regs<u16, 4, 4> = unsafe { Regs::new(0x1000_3000) };
// SAFETY: see above.
const CONTROL: Regs<u16, 4, 4> = unsafe { Regs::new(0x1000_3002) };

/// Counts when the timer before it overflows.
const COUNT_UP: u16 = 1 << 2;
const ENABLE: u16 = 1 << 7;

#[doc(alias = "TICKS_PER_SEC")]
pub const TICKS_PER_SECOND: u64 = 67_027_964;
const TICKS_PER_MILLISECOND: u64 = TICKS_PER_SECOND / 1000;

/// Starts the clock at zero. The program does this once, before anything else uses it.
#[doc(alias = "startChrono")]
pub fn start() {
    let count_up = |index| if index == 0 { 0 } else { COUNT_UP };
    for index in 0..4 {
        CONTROL.at(index).write(count_up(index));
        VALUE.at(index).write(0);
    }
    for index in 0..4 {
        CONTROL.at(index).write(count_up(index) | ENABLE);
    }
}

/// Ticks since [`start`].
pub fn ticks() -> u64 {
    let read = || (0..4).map(|index| VALUE.at(index).read()).rev();
    loop {
        let value = read().fold(0, |ticks, part| ticks << 16 | u64::from(part));
        // A timer that overflows between the reads would make the time jump.
        if read()
            .take(3)
            .eq([48, 32, 16].map(|shift| (value >> shift) as u16))
        {
            return value;
        }
    }
}

/// Milliseconds since [`start`].
#[doc(alias = "chrono")]
pub fn milliseconds() -> u64 {
    ticks() / TICKS_PER_MILLISECOND
}

#[doc(alias = "wait")]
pub fn wait_milliseconds(amount: u32) {
    let end = ticks() + u64::from(amount) * TICKS_PER_MILLISECOND;
    while ticks() < end {}
}
