// SPDX-License-Identifier: MIT OR GPL-2.0-or-later
// Copyright (C) 2016-2020 Aurora Wright, TuxSH
//! Sockets for Rosalina, next to those of the running program.

use core::net::Ipv4Addr;

use ctru_ipc::Request;
use ctru_services::Session;
use ctru_services::ac::Ac;
use ctru_services::ndm::{ExclusiveState, NdmU};
use ctru_services::soc::{Error, Soc};
use ctru_sys::svc::{self, Permission};
use ctru_sys::sync::Mutex;
use ctru_sys::{Handle, Horizon, Result, ResultCode};
use luma_abi::svc::RosalinaState;

use crate::memory::SystemMemory;
use crate::system;

/// Memory that the service keeps its buffers in.
const BUFFER_ADDRESS: u32 = 0x0800_0000;
const BUFFER_SIZE: u32 = 0x6_0000;

struct State {
    users: u32,
    service: Option<Service>,
    /// Keeps the wireless hardware connected while the console is closed.
    connection: Option<NdmU<Horizon>>,
}

struct Service {
    soc: Soc<Horizon>,
    /// Goes before the memory, which the service must not reach any more once it is free.
    _block: Handle,
    _memory: SystemMemory,
}

static STATE: Mutex<State> = Mutex::new(State {
    users: 0,
    service: None,
    connection: None,
});

/// Access to the socket service. It stays open as long as one of these exists.
#[derive(Debug)]
pub struct Network {
    soc: Soc<Horizon>,
}

impl Network {
    #[doc(alias = "miniSocInit")]
    pub fn open() -> Result<Self> {
        let mut state = STATE.lock();
        if state.service.is_none() {
            state.service = Some(Service::start()?);
            state.lock_connection();
            system::toggle_state(RosalinaState::NETWORK);
        }
        let network = state.service.as_ref().map(Service::share);
        let soc = luma_module::require(network.ok_or(()))?;
        state.users += 1;
        Ok(Self { soc })
    }

    #[doc(alias("socSocket", "socBind", "socListen", "socAccept", "socConnect"))]
    #[doc(alias("socPoll", "socSetsockopt", "socClose"))]
    #[doc(alias("socRecvfrom", "socSendto", "socRecv", "socSend"))]
    pub const fn soc(&self) -> &Soc<Horizon> {
        &self.soc
    }
}

impl Drop for Network {
    #[doc(alias("miniSocExit", "miniSocExitDirect"))]
    fn drop(&mut self) {
        let mut state = STATE.lock();
        state.users -= 1;
        if state.users == 0 {
            state.service = None;
            state.unlock_connection();
            system::toggle_state(RosalinaState::NETWORK);
        }
    }
}

impl Service {
    fn start() -> Result<Self> {
        const NOT_FOUND: ResultCode = ResultCode(-1);

        let system = system::get();
        if !system.srv.is_service_registered("soc:U")? {
            return Err(NOT_FOUND);
        }
        // SAFETY: the only request with an address of memory that outlives it is the one below. The
        // memory belongs to the service until its session is closed.
        #[allow(unsafe_code)]
        let session = unsafe { system.srv.service("soc:U") }?;
        let memory = SystemMemory::allocate(BUFFER_ADDRESS, BUFFER_SIZE)?;
        let (own, other) = (Permission::empty(), Permission::READ | Permission::WRITE);
        // SAFETY: nothing accesses the memory from here on, it is only given back.
        #[allow(unsafe_code)]
        let block =
            unsafe { svc::create_memory_block(memory.address(), memory.size(), own, other) }?;
        session.send(
            Request::new(0x1)
                .arg(memory.size())
                .process_id()
                .share(&[block.raw()]),
        )?;
        Ok(Self {
            soc: Soc::from_session(session),
            _block: block,
            _memory: memory,
        })
    }

    /// Another handle to the session, so that threads do not have to wait for each other.
    fn share(&self) -> Result<Soc<Horizon>> {
        let session = svc::duplicate_handle(self.soc.session())?;
        // SAFETY: it is the same session, and sockets only pass on buffers that they borrow.
        #[allow(unsafe_code)]
        let session = unsafe { Session::from_handle(session) };
        Ok(Soc::from_session(session))
    }
}

impl Drop for Service {
    #[doc(alias = "SOCU_Shutdown")]
    fn drop(&mut self) {
        // The service goes away with its session in any case.
        let _ = self.soc.shutdown_sockets();
    }
}

impl State {
    fn lock_connection(&mut self) {
        let system = system::get();
        if self.connection.is_some() || !system.has_service("ndm:u") {
            return;
        }
        self.connection = NdmU::open(&system.srv).ok().filter(|ndm| {
            ndm.enter_exclusive_state(ExclusiveState::INFRASTRUCTURE)
                // Without this, `ndm` changes to StreetPass when the console is closed.
                .and_then(|()| ndm.lock_state())
                .is_ok()
        });
    }

    fn unlock_connection(&mut self) {
        if let Some(ndm) = &self.connection
            && ndm
                .unlock_state()
                .and_then(|()| ndm.leave_exclusive_state())
                .is_ok()
        {
            self.connection = None;
        }
    }
}

/// Whether the service itself is at fault, so that more calls will not work either.
pub const fn is_service_error(error: Error) -> bool {
    /// Errors that the service does not have are above this.
    const UNKNOWN: i32 = 10_000;

    match error {
        Error::Service(_) => true,
        Error::Socket(errno) => errno.0 > UNKNOWN,
        Error::AddressInfo(_) => false,
    }
}

/// The code that stands for a failed socket call.
pub fn socket_code(error: Error) -> ResultCode {
    const FAILED: ResultCode = ResultCode(-1);

    match error {
        Error::Service(code) => code,
        _ => FAILED,
    }
}

/// Keeps the connection while sockets are in use, see [`release_connection`].
#[doc(alias = "miniSocLockState")]
pub fn keep_connection() {
    STATE.lock().lock_connection();
}

/// Lets go of the connection. With `force`, without telling `ndm`, which may have ended already.
#[doc(alias = "miniSocUnlockState")]
pub fn release_connection(force: bool) {
    let mut state = STATE.lock();
    if force {
        state.connection = None;
    } else {
        state.unlock_connection();
    }
}

/// Whether Rosalina uses the network.
#[doc(alias = "miniSocEnabled")]
pub fn is_active() -> bool {
    STATE.lock().service.is_some()
}

/// The address of the console while Rosalina uses the network.
#[doc(alias = "socGethostid")]
pub(crate) fn address() -> Option<Ipv4Addr> {
    let state = STATE.lock();
    let service = state.service.as_ref()?;
    Some(service.soc.host_id().unwrap_or(Ipv4Addr::UNSPECIFIED))
}

/// Whether the console is connected to an access point.
#[doc(alias = "Wifi__IsConnected")]
pub fn is_connected() -> bool {
    const NOT_CONNECTED: u32 = 1;

    Ac::open(&system::get().srv).is_ok_and(|ac| {
        ac.wifi_status().is_ok_and(|status| status > 0)
            && ac.status().is_ok_and(|status| status != NOT_CONNECTED)
    })
}
