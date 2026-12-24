// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2022 Aurora Wright, TuxSH
//! Takes buttons, sticks and touches from the network in addition to those of the console.

mod hooks;
mod patches;

use core::net::SocketAddrV4;
use core::sync::atomic::{AtomicBool, AtomicI32, Ordering::*};

use ctru_services::soc::{
    AddressFamily, Error, Linger, MessageFlags, PollEvents, PollFd, Protocol, SOL_SOCKET, Socket,
    SocketOption, SocketType,
};
use ctru_sys::svc::{self, ResetType};
use ctru_sys::sync::Event;
use ctru_sys::thread::{Stack, StaticThread};
use ctru_sys::{Horizon, Result, ResultCode, tls};

use crate::miscellaneous;
use crate::network::{self, Network, socket_code};
use crate::overlay::Overlay;
use crate::power::{self, notification};
use crate::tasks::SYSTEM_CORE;
use crate::{sleep, system};
use hooks::Hooks;

const PORT: u16 = 4950;
const TIMEOUT: ResultCode = ResultCode(0x0940_1BFE);
const FAILED: ResultCode = ResultCode(-1);

static STACK: Stack<0x4000> = Stack::new();
#[doc(alias = "inputRedirectionThread")]
static THREAD: StaticThread = StaticThread::new(&STACK);
#[doc(alias = "inputRedirectionEnabled")]
static IS_ENABLED: AtomicBool = AtomicBool::new(false);
#[doc(alias = "inputRedirectionThreadStartedEvent")]
static STARTED: Event = Event::new(ResetType::Sticky);
#[doc(alias = "inputRedirectionStartResult")]
static START_RESULT: AtomicI32 = AtomicI32::new(0);

pub(crate) fn is_enabled() -> bool {
    IS_ENABLED.load(Acquire)
}

#[doc(alias = "inputRedirectionCreateThread")]
fn start() -> Result {
    patches::set_active(true)?;
    STARTED.clear();
    let result = THREAD.start(0x20, SYSTEM_CORE, run).and_then(|()| {
        if !STARTED.wait_timeout(10_000_000_000) {
            return Err(TIMEOUT);
        }
        match START_RESULT.load(Acquire) {
            0 => Ok(()),
            code => Err(ResultCode(code)),
        }
    });
    if result.is_err() {
        IS_ENABLED.store(false, Release);
        let _ = patches::set_active(false);
    }
    result
}

/// Waits for at most `timeout` nanoseconds until the thread has ended.
#[doc(alias = "InputRedirection_Disable")]
pub fn stop(timeout: i64) -> Result {
    if !is_enabled() {
        return Ok(());
    }
    patches::set_active(false)?;
    IS_ENABLED.store(false, Release);
    if THREAD.join_timeout(timeout) {
        Ok(())
    } else {
        Err(TIMEOUT)
    }
}

#[doc(alias = "inputRedirectionThreadMain")]
fn run() {
    tls::set_srv_non_blocking(true);
    let start = |result: Result| {
        let code = result.map_or_else(|code| code.0, |()| 0);
        START_RESULT.store(code, Release);
        IS_ENABLED.store(result.is_ok(), Release);
        STARTED.signal();
    };
    let network = match Network::open() {
        Ok(network) => network,
        Err(code) => return start(Err(code)),
    };
    let socket = match open_socket(&network) {
        Ok(socket) => socket,
        Err(code) => return start(Err(code)),
    };
    start(Ok(()));
    receive(&network, &socket);
    IS_ENABLED.store(false, Release);
    let linger = Linger { on: 1, seconds: 0 };
    let _ = socket.set_option(SOL_SOCKET, SocketOption::SO_LINGER.0, &[linger]);
}

fn open_socket(network: &Network) -> Result<Socket<'_, Horizon>> {
    const TRIES: usize = 15;

    let soc = network.soc();
    let mut tries = 0;
    let socket = loop {
        match soc.socket(AddressFamily::INET, SocketType::DATAGRAM, Protocol::IP) {
            Ok(socket) => break socket,
            Err(Error::Service(_)) => return Err(FAILED),
            // There may be no connection yet.
            Err(_) => tries += 1,
        }
        if tries == TRIES {
            return Err(FAILED);
        }
        svc::sleep_thread(100_000_000);
    };
    let address = SocketAddrV4::new(soc.host_id()?, PORT);
    socket.bind(address).map_err(socket_code)?;
    Ok(socket)
}

fn receive(network: &Network, socket: &Socket<'_, Horizon>) {
    let should_run = || is_enabled() && !system::is_terminating();
    let hooks = Hooks::get();
    let mut packet = [0; Input::SIZE];
    let mut special = Special::empty();
    while should_run() {
        if sleep::wait_until_open() {
            while !network::is_connected() && should_run() {
                svc::sleep_thread(1_000_000_000);
            }
        }
        let sent = [PollFd::new(socket.id(), PollEvents::POLLIN)];
        let mut received = sent;
        match network.soc().poll_into(&sent, &mut received, 10) {
            Ok(1..) if received[0].returned.contains(PollEvents::POLLIN) => {}
            Err(Error::Service(_)) => return,
            _ => continue,
        }
        let Ok(size) = socket.receive(&mut packet, MessageFlags::empty()) else {
            return;
        };
        let Some(input) = Input::new(&packet[..size]) else {
            continue;
        };
        hooks.set_input(input.hid);
        if let Some((ir, new)) = input.additional {
            hooks.set_ir_input(ir);
            new.notifications(special).for_each(power::publish);
            special = new;
        }
    }
}

bitflags::bitflags! {
    /// Buttons that are no part of the usual input.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    struct Special: u32 {
        const HOME = 1 << 0;
        const POWER = 1 << 1;
        const POWER_LONG = 1 << 2;
        const _ = !0;
    }
}

impl Special {
    /// What the system hears about the changes since `before`.
    fn notifications(self, before: Self) -> impl Iterator<Item = u32> {
        let (pressed, released) = (self - before, before - self);
        let changes = [
            (pressed, Self::HOME, notification::HOME_PRESSED),
            (released, Self::HOME, notification::HOME_RELEASED),
            (pressed, Self::POWER, notification::POWER_PRESSED),
            (pressed, Self::POWER_LONG, notification::POWER_HELD),
        ];
        let changes = changes.into_iter();
        changes.filter_map(|(changed, button, id)| changed.contains(button).then_some(id))
    }
}

/// One packet of the protocol.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Input {
    /// Registers with buttons, touch and circle pad.
    hid: [u32; 3],
    /// Register with the additional controls of a New 3DS, and more buttons. Old clients do not
    /// send them.
    additional: Option<(u32, Special)>,
}

impl Input {
    const SIZE: usize = 20;
    const MIN_SIZE: usize = 12;

    fn new(packet: &[u8]) -> Option<Self> {
        let words = packet.as_chunks().0.iter();
        let mut words = words.map(|&bytes| u32::from_le_bytes(bytes));
        if packet.len() < Self::MIN_SIZE {
            return None;
        }
        Some(Self {
            hid: [words.next()?, words.next()?, words.next()?],
            additional: words.next().and_then(|ir| {
                let special = words.next()?;
                Some((ir, Special::from_bits_retain(special)))
            }),
        })
    }
}

#[doc(alias = "MiscellaneousMenu_InputRedirection")]
pub(crate) fn toggle(overlay: &Overlay) {
    let system = system::get();
    let outcome = if is_enabled() {
        Outcome::Stopped(stop(5_000_000_000))
    } else if system.has_service("soc:U") && (!system.is_new_3ds || system.has_service("ir:rst")) {
        miscellaneous::show_progress(overlay, "Starting InputRedirection...");
        Outcome::Started(start())
    } else {
        Outcome::TooEarly
    };
    outcome.show(overlay, system.is_new_3ds);
}

/// What happened to the redirection.
#[derive(Clone, Copy)]
enum Outcome {
    TooEarly,
    Started(Result),
    Stopped(Result),
}

impl Outcome {
    fn show(self, overlay: &Overlay, is_new_3ds: bool) {
        let show = |text: &dyn core::fmt::Display| miscellaneous::show_text(overlay, text);
        match self {
            Self::TooEarly => show(
                &"Can't start the input redirection before the system\n\
                  has finished loading.",
            ),
            Self::Started(Ok(())) => show(&"Starting InputRedirection... OK."),
            Self::Started(Err(code)) => show(&format_args!(
                "Starting InputRedirection... failed (0x{:08x}).",
                code.0
            )),
            Self::Stopped(Ok(())) => show(&if is_new_3ds {
                "InputRedirection stopped successfully.\n\n\
                 This might cause a key press to be repeated in\n\
                 HOME Menu for no reason.\n\n\
                 Just pressing ZL/ZR on the console is enough to fix\nthis.\n"
            } else {
                "InputRedirection stopped successfully.\n\n"
            }),
            Self::Stopped(Err(code)) => show(&format_args!(
                "Failed to stop InputRedirection (0x{:08x}).",
                code.0
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    extern crate std;

    use std::vec::Vec;

    use super::*;
    use crate::testing::assert_page;

    #[test]
    fn reads_packets() {
        let packet: Vec<u8> = (0..20).collect();
        let hid = [0x0302_0100, 0x0706_0504, 0x0B0A_0908];
        let short = Input {
            hid,
            additional: None,
        };
        assert_eq!(Input::new(&packet[..11]), None);
        assert_eq!(Input::new(&packet[..12]), Some(short));
        assert_eq!(Input::new(&packet[..19]), Some(short));
        let special = Special::from_bits_retain(0x1312_1110);
        let additional = Some((0x0F0E_0D0C, special));
        assert_eq!(Input::new(&packet), Some(Input { hid, additional }));
    }

    #[test]
    fn tells_the_system_about_buttons() {
        let ids = |before: u32, now: u32| {
            let [before, now] = [before, now].map(Special::from_bits_retain);
            now.notifications(before).collect::<Vec<_>>()
        };
        assert_eq!(ids(0, 0b111), [0x204, 0x202, 0x203]);
        assert_eq!(ids(0b111, 0b111), []);
        assert_eq!(ids(0b111, 0), [0x205]);
        assert_eq!(ids(0b001, 0b110), [0x205, 0x202, 0x203]);
    }

    #[test]
    fn pages_look_like_the_original() {
        let pages = [
            ("redirection_too_early", Outcome::TooEarly, false),
            ("redirection_started", Outcome::Started(Ok(())), true),
            ("redirection_failed", Outcome::Started(Err(TIMEOUT)), true),
            ("redirection_stopped", Outcome::Stopped(Ok(())), false),
            ("redirection_stopped_new", Outcome::Stopped(Ok(())), true),
            ("redirection_busy", Outcome::Stopped(Err(TIMEOUT)), true),
        ];
        for (name, outcome, is_new_3ds) in pages {
            assert_page(name, |overlay| outcome.show(overlay, is_new_3ds));
        }
    }
}
