// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! What all threads of Rosalina share: services that stay open, and what the system is about to do.

use core::ffi::CStr;
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering::*};

use ctru_services::Session;
use ctru_services::fs::Fs;
use ctru_services::pmapp::PmApp;
use ctru_services::pmdbg::PmDbg;
use ctru_services::srv::Srv;
use ctru_sys::svc::{self, ResetType};
use ctru_sys::sync::OnceLock;
use ctru_sys::{Handle, Horizon, RawHandle, Result, tls};
use luma_abi::svc::{KernelState, New3dsInfo, RosalinaState, SystemInfo};
use luma_module::{connect_srv, require};

/// The services that exist from the start. Open all others only while they are in use, because they
/// come later and have few sessions.
#[derive(Debug)]
pub struct System {
    pub srv: Srv<Horizon>,
    pub fs: Fs<Horizon>,
    pub pm_app: PmApp<Horizon>,
    pub pm_dbg: PmDbg<Horizon>,
    pub is_new_3ds: bool,
    termination: Handle,
}

static SYSTEM: OnceLock<System> = OnceLock::new();

/// Opens the services. Runs once, before any other thread starts.
#[doc(alias = "initSystem")]
#[inline(never)]
pub fn start() -> &'static System {
    /// Requests of Rosalina go before those of programs.
    const FILE_PRIORITY: u32 = -16i32 as u32;

    tls::set_srv_non_blocking(true);
    let srv = connect_srv();
    let system = System {
        pm_app: require(PmApp::open(&srv)),
        pm_dbg: require(PmDbg::open(&srv)),
        fs: require(Fs::open(&srv)),
        is_new_3ds: luma_svc::new_3ds_info(New3dsInfo::ClockRate).is_ok(),
        termination: require(svc::create_event(ResetType::Sticky)),
        srv,
    };
    require(system.fs.set_priority(FILE_PRIORITY));
    require(SYSTEM.set(system));
    get()
}

/// # Panics
///
/// Before [`start`].
pub fn get() -> &'static System {
    SYSTEM.get().expect("the system is started first")
}

impl System {
    /// Whether a service exists already.
    #[doc(alias = "isServiceUsable")]
    pub fn has_service(&self, name: &str) -> bool {
        self.srv.is_service_registered(name).unwrap_or(false)
    }

    /// Event that stays signaled once the system shuts down.
    #[doc(alias = "preTerminationEvent")]
    pub fn termination_event(&self) -> RawHandle {
        self.termination.raw()
    }
}

static SHOULD_CLOSE: AtomicBool = AtomicBool::new(false);
static IS_TERMINATING: AtomicBool = AtomicBool::new(false);
static MENU_BLOCKS: AtomicU32 = AtomicU32::new(0);

/// Whether menus have to close, for example because the console goes to sleep.
#[doc(alias = "menuShouldExit")]
pub fn should_close() -> bool {
    SHOULD_CLOSE.load(Acquire)
}

pub fn set_should_close(value: bool) {
    SHOULD_CLOSE.store(value, Release);
}

/// Whether the system shuts down, so that threads have to end.
#[doc(alias = "preTerminationRequested")]
pub fn is_terminating() -> bool {
    IS_TERMINATING.load(Acquire)
}

/// Makes all menus close and all threads end.
pub fn terminate() {
    set_should_close(true);
    IS_TERMINATING.store(true, Release);
    require(svc::signal_event(get().termination_event()));
}

/// Keeps the menu closed for as long as `value` is not zero. A plugin asks for that.
#[doc(alias = "g_blockMenuOpen")]
pub fn block_menu(value: u32) {
    MENU_BLOCKS.store(value, Release);
}

pub(crate) fn is_menu_blocked() -> bool {
    MENU_BLOCKS.load(Acquire) != 0
}

/// Another handle to a session that some process has with the service `name`, because services have
/// only few of them.
#[allow(unsafe_code)]
pub(crate) fn share_session(name: &CStr) -> Result<Session<Horizon>> {
    let session = luma_svc::steal_client_session(name)?;
    // SAFETY: the requests of the clients only carry addresses that they borrow.
    Ok(unsafe { Session::from_handle(session) })
}

/// One value from the kernel extension. These always exist.
pub fn info(parameter: SystemInfo) -> i64 {
    require(luma_svc::system_info(parameter))
}

/// Flips `state` in the kernel, which holds or releases the threads that belong to it.
#[allow(unsafe_code)]
pub fn toggle_state(state: RosalinaState) {
    // SAFETY: the only parameter is a set of flags.
    let result = unsafe {
        luma_svc::set_kernel_state(KernelState::ToggleRosalinaState, [state.bits(), 0, 0])
    };
    require(result);
}
