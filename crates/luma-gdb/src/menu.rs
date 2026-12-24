// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2020 Aurora Wright, TuxSH
//! The menu of the debugger.

use core::fmt::{self, Display, Formatter};

use ctru_sys::Result;
use luma_gdb_core::NextApplicationError;
use luma_menu::canvas::Color;
use luma_menu::menu::{Item, Menu};
use luma_menu::overlay::Overlay;
use luma_menu::system;

use crate::{OFFLINE, SERVER, disable, enable};

pub const ITEM: Item = Item::open("Debugger options...", &MENU);

const TITLE: &str = "Debugger options menu";
const STARTING: &str = "Starting debugger...";

#[doc(alias = "debuggerMenu")]
static MENU: Menu = Menu {
    title: TITLE,
    items: &[
        Item::run("Enable debugger", show_enable),
        Item::run("Disable debugger", show_disable),
        Item::run(
            "Force-debug next application at launch",
            show_next_application,
        ),
    ],
};

/// What happened to the debugger.
#[derive(Clone, Copy)]
enum Outcome {
    AlreadyEnabled,
    TooEarly,
    Enabled(Result),
    NotEnabled,
    Disabled(Result),
    NextApplication(core::result::Result<u16, NextApplicationError>),
}

impl Display for Outcome {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::AlreadyEnabled => f.write_str("Already enabled!"),
            Self::TooEarly => {
                f.write_str("Can't start the debugger before the system has fi-\nnished loading.")
            }
            Self::Enabled(Ok(())) => write!(f, "{STARTING} OK."),
            Self::Enabled(Err(code)) => write!(f, "{STARTING} failed (0x{:08x}).", code.0),
            Self::NotEnabled => f.write_str("Debugger not enabled."),
            Self::Disabled(Ok(())) => f.write_str("Debugger disabled successfully."),
            Self::Disabled(Err(code)) => {
                write!(f, "Failed to disable debugger (0x{:08x}).", code.0)
            }
            Self::NextApplication(Ok(port)) => write!(
                f,
                "Operation succeeded.\n\
                 Use port {port} to connect to the next launched\n\
                 application.",
            ),
            Self::NextApplication(Err(NextApplicationError::AlreadyOffered)) => {
                f.write_str("Operation already performed.")
            }
            Self::NextApplication(Err(NextApplicationError::NoSlot)) => f.write_str(
                "Failed to allocate a slot.\n\
                 Please unselect a process in the process list first",
            ),
            Self::NextApplication(Err(NextApplicationError::Failed(code))) => {
                write!(f, "Operation failed (0x{:08x}).", code.0)
            }
        }
    }
}

fn show(overlay: &Overlay, outcome: Outcome) {
    overlay.show(|canvas| {
        canvas.print(10, 10, Color::TITLE, TITLE);
        canvas.print(10, 30, Color::WHITE, outcome);
    });
}

#[doc(alias = "DebuggerMenu_EnableDebugger")]
fn show_enable(overlay: &Overlay) {
    let outcome = if SERVER.is_running() {
        Outcome::AlreadyEnabled
    } else if !system::get().has_service("soc:U") {
        Outcome::TooEarly
    } else {
        overlay.draw(|canvas| {
            canvas.print(10, 10, Color::TITLE, TITLE);
            canvas.print(10, 30, Color::WHITE, STARTING);
        });
        Outcome::Enabled(enable())
    };
    show(overlay, outcome);
}

#[doc(alias = "DebuggerMenu_DisableDebugger")]
fn show_disable(overlay: &Overlay) {
    let outcome = if SERVER.is_enabled() {
        Outcome::Disabled(disable())
    } else {
        Outcome::NotEnabled
    };
    show(overlay, outcome);
}

#[doc(alias = "DebuggerMenu_DebugNextApplicationByForce")]
fn show_next_application(overlay: &Overlay) {
    let outcome = if SERVER.is_enabled() {
        Outcome::NextApplication(SERVER.offer_next_application(&OFFLINE))
    } else {
        Outcome::NotEnabled
    };
    show(overlay, outcome);
}

#[cfg(test)]
mod tests {
    extern crate std;

    use std::string::ToString;

    use ctru_sys::ResultCode;

    use super::*;

    #[test]
    fn texts_are_those_of_the_original() {
        let failed = ResultCode(0xD8E0_07F7_u32 as i32);
        let next = Outcome::NextApplication;
        let texts = [
            (Outcome::Enabled(Ok(())), "Starting debugger... OK."),
            (
                Outcome::Enabled(Err(ResultCode(-1))),
                "Starting debugger... failed (0xffffffff).",
            ),
            (
                Outcome::Disabled(Err(crate::TIMEOUT)),
                "Failed to disable debugger (0x09401bfe).",
            ),
            (
                next(Ok(4003)),
                "Operation succeeded.\nUse port 4003 to connect to the next launched\napplication.",
            ),
            (
                next(Err(NextApplicationError::NoSlot)),
                "Failed to allocate a slot.\nPlease unselect a process in the process list first",
            ),
            (
                next(Err(NextApplicationError::Failed(failed))),
                "Operation failed (0xd8e007f7).",
            ),
        ];
        for (outcome, text) in texts {
            assert_eq!(outcome.to_string(), text);
        }
    }
}
