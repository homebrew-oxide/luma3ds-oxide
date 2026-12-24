// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! Tells the plugin what happens, and learns from the kernel what the game does.
#![allow(unsafe_code)]

use core::ptr;
use core::sync::atomic::{AtomicI32, Ordering::*};

use ctru_sys::svc::{self, ArbitrationType, ResetType};
use ctru_sys::sync::OnceLock;
use ctru_sys::{Handle, RawHandle};
use luma_abi::svc::KernelState;
use luma_mmio::Reg;
use luma_module::require;

/// What the plugin can expect.
#[doc(alias = "PLG_Event")]
#[repr(i32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// Nothing, or the end of what was announced before. In the word for answers, it is the answer.
    Ok = 0,
    SleepEntry = 1,
    SleepExit = 2,
    AboutToSwap = 3,
    AboutToExit = 4,
    HomeEnter = 5,
    HomeExit = 6,
}

/// Not answered yet.
#[doc(alias = "PLG_WAIT")]
const WAIT: i32 = -1;

/// What the game does. The kernel extension reads it.
#[doc(alias = "PLG_CFG_STATUS")]
#[repr(transparent)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GameState(u32);

impl GameState {
    /// There is no game with a plugin.
    pub const NONE: Self = Self(0);
    pub const RUNNING: Self = Self(1);
    #[doc(alias = "PLG_CFG_INHOME")]
    pub const IN_HOME_MENU: Self = Self(2);
    pub const EXITING: Self = Self(3);
}

/// What the kernel extension adds to a [`GameState`] before it asks the loader to react.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    /// To or from the HOME menu.
    #[doc(alias = "PLG_CFG_HOME_EVENT")]
    HomeMenu,
    #[doc(alias = "PLG_CFG_EXIT_EVENT")]
    Exit,
}

/// The words that the plugin sees. Nothing else shares their line of the cache, because they are
/// only accessed without it.
#[repr(align(32))]
struct Words([AtomicI32; 8]);

static WORDS: Words = Words([const { AtomicI32::new(0) }; 8]);

#[derive(Debug)]
pub struct Channel {
    event: &'static AtomicI32,
    reply: &'static AtomicI32,
    state: Reg<u32>,
    arbiter: Handle,
    /// Signaled by the kernel. The kernel extension keeps it.
    _kernel_event: Handle,
}

static CHANNEL: OnceLock<Channel> = OnceLock::new();

/// Tells the kernel about the loader. Runs once.
pub fn start() {
    /// Part of the configuration memory that has the [`GameState`].
    const STATE_ADDRESS: u32 = 0x1FF8_00F0;

    let kernel_event = require(svc::create_event(ResetType::OneShot));
    let parameters = [kernel_event.raw().0, 0, 0];
    // SAFETY: the parameter is the handle of an event, which stays open.
    let _ = unsafe { luma_svc::set_kernel_state(KernelState::SetPluginEvent, parameters) };

    let words = WORDS.0.as_ptr().addr() as u32;
    // SAFETY: the words are mapped.
    unsafe { luma_svc::flush_data_cache_range(words, size_of::<Words>() as u32) };
    let word = |index: u32| {
        let shared = uncached(words + 4 * index);
        // SAFETY: the mapping of the physical memory is always there, and the static as well. All
        // processes use atomic operations or single words.
        unsafe { AtomicI32::from_ptr(ptr::with_exposed_provenance_mut(shared as usize)) }
    };
    let channel = Channel {
        event: word(0),
        reply: word(1),
        // SAFETY: a word of the configuration memory that only the plugin loader uses.
        state: unsafe { Reg::new(uncached(STATE_ADDRESS) as usize) },
        arbiter: require(svc::create_address_arbiter()),
        _kernel_event: kernel_event,
    };
    require(CHANNEL.set(channel).map_err(drop));
}

/// # Panics
///
/// Before [`start`].
pub fn channel() -> &'static Channel {
    CHANNEL.get().expect("the plugin loader is started first")
}

/// Where all processes see `address` of this process, without a cache and with full access.
#[doc(alias = "PA_FROM_VA_PTR")]
pub fn uncached(address: u32) -> u32 {
    physical(address) | 1 << 31
}

fn physical(address: u32) -> u32 {
    require(luma_svc::physical_address(address, false).ok_or(()))
}

impl Channel {
    /// Addresses of the words for events and answers.
    pub fn addresses(&self) -> [u32; 2] {
        [self.event, self.reply].map(|word| word.as_ptr().addr() as u32)
    }

    pub fn arbiter(&self) -> RawHandle {
        self.arbiter.raw()
    }

    #[doc(alias = "PLG__NotifyEvent")]
    pub fn notify(&self, event: Event) {
        self.event.swap(event as i32, AcqRel);
    }

    /// Wakes the thread of the plugin that waits for an event.
    pub fn wake_plugin(&self) {
        let _ = svc::arbitrate_address(self.arbiter(), self.event, ArbitrationType::Signal, 1, 0);
    }

    /// Waits until the plugin has answered, for up to `timeout` nanoseconds.
    #[doc(alias = "PLG__WaitForReply")]
    pub fn wait_for_reply(&self, timeout: i64) {
        self.reply.swap(WAIT, AcqRel);
        let kind = ArbitrationType::WaitIfLessThanTimeout;
        // Without an answer, everything goes on as well.
        let _ = svc::arbitrate_address(self.arbiter(), self.reply, kind, Event::Ok as i32, timeout);
    }

    #[doc(alias = "PLG__GetConfigMemoryStatus")]
    pub fn game_state(&self) -> GameState {
        GameState(self.state.read() & 0xFFFF)
    }

    #[doc(alias = "PLG__SetConfigMemoryStatus")]
    pub fn set_game_state(&self, state: GameState) {
        self.state.write(state.0);
    }

    #[doc(alias = "PLG__GetConfigMemoryEvent")]
    pub fn change(&self) -> Option<Change> {
        match self.state.read() >> 16 {
            1 => Some(Change::HomeMenu),
            2 => Some(Change::Exit),
            _ => None,
        }
    }
}
