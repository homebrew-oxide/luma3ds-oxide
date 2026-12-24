// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! Has the loader start games with a larger memory mode, so that a plugin fits next to them.

use core::sync::atomic::{AtomicU32, Ordering::*};

use ctru_ipc::Request;
use ctru_services::Session;
use ctru_sys::{Horizon, Result};
use luma_menu::system;

/// Only asks for the current value. The modes are the ones of `MemoryModeOverride` of the loader.
const QUERY: u32 = 1 << 0;
/// 80 MiB for games on an Old 3DS.
const LARGER_MODE: u32 = 1 << 1 | 3 << 3;

/// What counted before.
#[doc(alias = "g_memorymodeoverridebackup")]
static PREVIOUS: AtomicU32 = AtomicU32::new(0);

#[doc(alias = "PluginLoader__SetMode3AppMode")]
pub fn enlarge() -> Result {
    let loader = connect()?;
    PREVIOUS.store(control(&loader, QUERY)?, Release);
    control(&loader, LARGER_MODE).map(drop)
}

/// Undoes [`enlarge`]. The loader must not wait for Rosalina meanwhile.
#[doc(alias = "j_PluginLoader__SetMode3AppMode")]
pub fn restore() {
    // Without the loader, no game starts either.
    let _ = connect().and_then(|loader| control(&loader, PREVIOUS.load(Acquire)));
}

fn connect() -> Result<Session<Horizon>> {
    // SAFETY: the only request that `control` sends has no addresses.
    #[allow(unsafe_code)]
    unsafe {
        system::get().srv.service("Loader")
    }
}

#[doc(alias = "ControlApplicationMemoryModeOverride")]
fn control(loader: &Session<Horizon>, value: u32) -> Result<u32> {
    let reply = loader.send(Request::new(0x101).arg(value))?;
    Ok(reply.get(2))
}
