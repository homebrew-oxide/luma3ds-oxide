// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! `SendSyncRequest`, with answers of the extension to some of the requests.

use core::sync::atomic::{AtomicU32, Ordering::Relaxed};

use luma_config::Options;
use luma_k11::crash::THUMB;
use luma_k11::locale::{Answer, Locale, LocaleTable};
use luma_k11::objects::ClientSession;
use luma_k11::request::{Request, empty_response};
use luma_k11::result::ResultCode;
use luma_k11::session::ServiceName;

use crate::kernel::{call, kernel, version};
use crate::lock::Locked;
use crate::object::{Caller, Object, field};
use crate::plugin::{self, PluginEvent};
use crate::scheduler::title_id;
use crate::start::parameters;
use crate::{session, user};

use super::state;

type CommandBuffer = [AtomicU32; 64];

#[doc(alias("processLangemuAttributes", "processLangemuLock"))]
static LOCALES: Locked<LocaleTable> = Locked::new(LocaleTable::new());

/// Sets what `cfg` tells a title. Returns whether there was room.
pub fn add_locale(locale: Locale) -> bool {
    LOCALES.with(|locales| locales.insert(locale))
}

#[doc(alias = "SendSyncRequestHook")]
pub extern "C" fn send_sync_request(handle: u32) -> ResultCode {
    let caller = Caller::new();
    let header = caller.command_buffer()[0].load(Relaxed);
    if let Some(request) = Request::new(header)
        && let Some(result) = intercept(&caller, handle, request, header)
    {
        return result;
    }
    // SAFETY: the kernel checks the handle.
    unsafe { call::send_sync_request(handle) }
}

/// Nothing if the service has to answer.
#[inline(never)]
fn intercept(caller: &Caller, handle: u32, request: Request, header: u32) -> Option<ResultCode> {
    let buffer = caller.command_buffer();
    let is_wanted = match request {
        Request::Network => {
            state::has_used_network() && caller.process().id() >= kernel().built_in_modules
        }
        Request::SetPowerLedPattern | Request::SetLedBrightness => {
            state::led_brightness_override() == 0
        }
        _ => true,
    };
    if !is_wanted {
        return None;
    }

    let object = caller.process().handle_table().object(handle)?;
    let session = object.get().downcast::<ClientSession>()?.parent()?;
    let info = session::info_of(session.address())?;
    if !request.is_for(header, info.name, version()) {
        return None;
    }
    match request {
        Request::Network | Request::SetLedBrightness => {
            answer_with_success(buffer, header);
            Some(ResultCode::SUCCESS)
        }
        Request::FatalError => ignore_fatal_error(caller, buffer),
        Request::Locale => answer_for_locale(caller, buffer),
        Request::GetServiceHandle => Some(service_handle(caller, buffer, handle)),
        Request::Publish => {
            const PLUGIN_LOADER_IS_DONE: u32 = 0x1002;
            if buffer[1].load(Relaxed) != PLUGIN_LOADER_IS_DONE {
                return None;
            }
            plugin::wake_application();
            answer_with_success(buffer, header);
            Some(ResultCode::SUCCESS)
        }
        Request::ReceiveParameter => receive_parameter(buffer, handle),
        Request::SetPowerLedPattern => {
            const SLEEP_MODE: u32 = 2;
            // The LED would breathe. The automatic pattern keeps it off, but still shows a low
            // battery in red.
            let pattern = buffer[1].load(Relaxed);
            if pattern & 0xFF == SLEEP_MODE {
                buffer[1].store(pattern & !0xFF, Relaxed);
            }
            None
        }
    }
}

fn answer_with_success(buffer: &CommandBuffer, header: u32) {
    buffer[0].store(empty_response(header), Relaxed);
    buffer[1].store(0, Relaxed);
}

/// Has `ERRF:Throw` return for errors that do not matter.
#[doc(alias = "doErrfThrowHook")]
fn ignore_fatal_error(caller: &Caller, buffer: &CommandBuffer) -> Option<ResultCode> {
    /// The hardware for head tracking does not work.
    const QTM_ERROR: u32 = 0xF961_83FE;
    const LOGGED: u8 = 5;

    let is_ignored = parameters()
        .info
        .options
        .contains(Options::SAFE_FIRM_ROSALINA)
        && field!(caller.process().code_set(), name).starts_with(b"qtm\0")
        && buffer[2].load(Relaxed) == QTM_ERROR;
    if !is_ignored {
        return None;
    }
    // The library of the SDK returns if the type of the error says that it is only logged. It looks
    // at its own copy, whose address is in r6, or in r4 of Thumb code.
    let end = field!(caller.thread(), end_of_context);
    let saved = |offset: u32| {
        // SAFETY: the kernel keeps the registers of the program there during a supervisor call.
        unsafe { Object::<u32>::new(end - offset).map_or(0, |word| word.as_ptr().read_volatile()) }
    };
    let is_thumb = saved(0xCC) & THUMB != 0;
    let error = saved(0x110 - if is_thumb { 4 * 4 } else { 4 * 6 });
    // SAFETY: the program has just used this address itself.
    unsafe { user::write_unchecked(error, LOGGED) };
    answer_with_success(buffer, 0x1_0800);
    Some(ResultCode::SUCCESS)
}

fn answer_for_locale(caller: &Caller, buffer: &CommandBuffer) -> Option<ResultCode> {
    let title = title_id(caller.process().code_set());
    let [header, first, second, third, ..] = buffer;
    let request = [header, first, second, third].map(|word| word.load(Relaxed));
    let answer = LOCALES.with(|locales| locales.answer(title, request))?;
    let output = buffer[4].load(Relaxed);
    // SAFETY: the program vouches for the address of its buffer.
    let write = |offset, value: u8| unsafe { user::write_unchecked(output + offset, value) };
    match answer {
        Answer::Region { header, region } => {
            buffer[0].store(header, Relaxed);
            buffer[1].store(0, Relaxed);
            buffer[2].store(region.into(), Relaxed);
        }
        Answer::Language { header, language } => {
            buffer[0].store(header, Relaxed);
            buffer[1].store(0, Relaxed);
            write(0, language);
        }
        Answer::Country { country, state } => {
            if let Some(country) = country {
                write(3, country);
            }
            if let Some(state) = state {
                write(2, state);
            }
            write(1, 0);
            write(0, 0);
        }
    }
    Some(ResultCode::SUCCESS)
}

/// Remembers which service the new session belongs to.
fn service_handle(caller: &Caller, buffer: &CommandBuffer, handle: u32) -> ResultCode {
    let [_, low, high, ..] = buffer;
    let name = u64::from(high.load(Relaxed)) << 32 | u64::from(low.load(Relaxed));
    let name = ServiceName::new(&name.to_le_bytes());
    // SAFETY: the kernel checks the handle.
    let result = unsafe { call::send_sync_request(handle) };
    if result != ResultCode::SUCCESS {
        // Old kernels leave the handle as it was, and programs close it.
        buffer[3].store(0, Relaxed);
        return result;
    }
    if let Some(object) = caller
        .process()
        .handle_table()
        .object(buffer[3].load(Relaxed))
        && let Some(client) = object.get().downcast::<ClientSession>()
        && let Some(session) = client.parent()
    {
        session::remember(session, name);
    }
    result
}

/// Tells the plugin loader when the HOME menu opens or closes.
fn receive_parameter(buffer: &CommandBuffer, handle: u32) -> Option<ResultCode> {
    const APPLICATION: u32 = 0x300;
    const RESPONSE: u32 = 3;
    if buffer[1].load(Relaxed) != APPLICATION {
        return None;
    }
    // SAFETY: the kernel checks the handle.
    let result = unsafe { call::send_sync_request(handle) };
    if !result.is_error() {
        let command = buffer[3].load(Relaxed);
        // Any command wakes the application up.
        let is_event = match plugin::status() {
            plugin::status::RUNNING => command == RESPONSE,
            plugin::status::IN_HOME_MENU => true,
            _ => false,
        };
        if is_event {
            plugin::signal(PluginEvent::HomeMenu, None);
        }
    }
    Some(result)
}
