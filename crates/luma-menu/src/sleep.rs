// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! Lets threads wait while the console is closed.

use core::sync::atomic::{AtomicBool, Ordering::*};

use ctru_sys::svc::ResetType;
use ctru_sys::sync::Event;

static IS_CLOSED: AtomicBool = AtomicBool::new(false);
static OPENED: Event = Event::new(ResetType::Sticky);

/// Tells [`wait_until_open`] about the shell of the console.
#[doc(alias = "Sleep__HandleNotification")]
pub fn set_closed(is_closed: bool) {
    if is_closed {
        OPENED.clear();
        IS_CLOSED.store(true, Release);
    } else {
        IS_CLOSED.store(false, Release);
        OPENED.signal();
    }
}

/// Waits while the console is closed. Returns whether it was, so that connections may be gone.
#[doc(alias = "Sleep__Status")]
pub fn wait_until_open() -> bool {
    let was_closed = IS_CLOSED.load(Acquire);
    if was_closed {
        OPENED.wait();
    }
    was_closed
}
