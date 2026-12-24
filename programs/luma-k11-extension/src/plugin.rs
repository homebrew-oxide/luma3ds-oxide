// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! Events for the plugin loader in Rosalina.

use core::sync::atomic::{AtomicU32, Ordering::Relaxed};

use luma_k11::objects::Event;
use luma_k11::request;

use crate::cpu;
use crate::kernel::{CONFIGURATION, call};
use crate::object::{Caller, Object};
use crate::session;

/// State of the plugin loader.
#[doc(alias = "PLG_CFG_STATUS")]
pub mod status {
    #[doc(alias = "PLG_CFG_RUNNING")]
    pub const RUNNING: u32 = 1;
    /// The HOME menu is open.
    #[doc(alias = "PLG_CFG_INHOME")]
    pub const IN_HOME_MENU: u32 = 2;
}

/// Something that the plugin loader has to handle.
#[derive(Clone, Copy)]
#[repr(u32)]
pub enum PluginEvent {
    /// The HOME menu opens or closes.
    #[doc(alias = "PLG_CFG_HOME_EVENT")]
    HomeMenu = 1 << 16,
    /// The application ends.
    #[doc(alias = "PLG_CFG_EXIT_EVENT")]
    Exit = 2 << 16,
}

/// Address of the event that says that the plugin loader is done.
#[doc(alias = "signalPluginEvent")]
static DONE_EVENT: AtomicU32 = AtomicU32::new(0);

fn done_event() -> Option<Object<'static, Event>> {
    // SAFETY: the extension never gives its reference to the event back.
    unsafe { Object::new(DONE_EVENT.load(Relaxed)) }
}

/// Only the first event counts.
pub fn set_done_event(handle: u32) {
    if handle != 0 && done_event().is_none() {
        let caller = Caller::new();
        if let Some(event) = caller.process().handle_table().object(handle) {
            DONE_EVENT.store(event.leak(), Relaxed);
        }
    }
}

/// Word in the configuration page that the extension shares with Rosalina.
#[doc(alias = "PLG_GetStatusWord")]
fn status_word() -> *mut u32 {
    cpu::uncached_pointer(CONFIGURATION.get().page + 0xF0)
}

/// One of [`status`], or another value.
#[doc(alias = "PLG_GetStatus")]
pub fn status() -> u32 {
    // SAFETY: the page is always mapped.
    unsafe { status_word().read_volatile() & 0xFFFF }
}

/// Tells Rosalina about `event` and waits until it is done, at most `timeout` nanoseconds.
#[doc(alias("PLG_SignalEvent", "PLG_SignalEventWithTimeout"))]
pub fn signal(event: PluginEvent, timeout: Option<i64>) {
    const PUBLISH_TO_SUBSCRIBER: u32 = 0xC_0080;
    const EVENT_NOTIFICATION: u32 = 0x1001;

    // SAFETY: the page is always mapped, and only this side sets the bits.
    unsafe {
        let word = status_word();
        word.write_volatile(word.read_volatile() | event as u32);
    }

    let caller = Caller::new();
    let buffer = caller.command_buffer();
    let [header, first, second, ..] = buffer;
    let backup = [header, first, second].map(|word| word.load(Relaxed));
    if let Some(service_manager) = session::first_of(request::SRV) {
        // SAFETY: the session is known, so it is alive.
        let client = unsafe { Object::new(session::client_of(&service_manager)) };
        if let Some(Ok(handle)) = client.map(|client| caller.create_handle(client)) {
            for (word, value) in buffer
                .iter()
                .zip([PUBLISH_TO_SUBSCRIBER, EVENT_NOTIFICATION, 0])
            {
                word.store(value, Relaxed);
            }
            // SAFETY: the calls only take the handle.
            unsafe {
                call::send_sync_request(handle);
                call::close_handle(handle);
            }
        }
    }
    for (word, value) in buffer.iter().zip(backup) {
        word.store(value, Relaxed);
    }

    if let Some(done) = done_event() {
        // SAFETY: both objects are alive.
        unsafe {
            call::wait_synchronization(
                0,
                caller.thread().as_ptr(),
                done.as_ptr(),
                timeout.unwrap_or(-1),
            );
        }
    }
}

/// Lets the thread in [`signal`] go on.
#[doc(alias = "PLG__WakeAppThread")]
pub fn wake_application() {
    if let Some(done) = done_event() {
        // SAFETY: the event is alive.
        unsafe { call::signal_event_object(done.as_ptr()) };
    }
}
