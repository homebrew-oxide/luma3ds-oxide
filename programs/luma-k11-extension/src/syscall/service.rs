// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! `ConnectToPort` and `ControlService`.

use luma_abi::svc::ServiceOperation;
use luma_k11::objects::{AutoObject, ClientSession, ServerSession};
use luma_k11::result::ResultCode;
use luma_k11::session::ServiceName;

use crate::kernel::call;
use crate::object::{Caller, Object};
use crate::{session, user};

use super::with_output;

/// Remembers the name of the port that the new session belongs to.
#[doc(alias = "ConnectToPortHook")]
pub extern "C" fn connect_to_port(_unused: u32, name: u32) -> u64 {
    let port_name = if name == 0 {
        ServiceName::default()
    } else {
        match user::read_name(name) {
            Ok(name) => name,
            Err(error) => return with_output(error, 0),
        }
    };
    let mut handle = 0;
    // SAFETY: the variable is writable, and the kernel checks the address of the name.
    let result = unsafe { call::connect_to_port(&mut handle, name) };
    if result != ResultCode::SUCCESS {
        // Old kernels leave the handle as it was, and programs close it.
        return with_output(result, 0);
    }
    let caller = Caller::new();
    if let Some(object) = caller.process().handle_table().object(handle) {
        // SAFETY: the kernel has just made this handle for a client session.
        let client = unsafe { Object::<ClientSession>::new(object.get().address()) };
        if let Some(session) = client.and_then(Object::<ClientSession>::parent) {
            session::remember(session, port_name);
        }
    }
    with_output(result, handle)
}

#[doc(alias = "ControlService")]
pub extern "C" fn control_service(operation: u32, a: u32, b: u32) -> ResultCode {
    let result = match ServiceOperation::from_raw(operation) {
        Some(ServiceOperation::StealClientSession) => steal_client_session(a, b),
        Some(ServiceOperation::GetName) => service_name(a, b),
        None => Err(ResultCode::NOT_IMPLEMENTED),
    };
    result.into()
}

fn steal_client_session(output: u32, name: u32) -> Result<(), ResultCode> {
    let name = user::read_name(name)?;
    let info = session::first_of(name).ok_or(ResultCode::TIMEOUT)?;
    // SAFETY: the session is known, so it is alive.
    let client = unsafe { Object::<AutoObject>::new(session::client_of(&info)) };
    let client = client.ok_or(ResultCode::TIMEOUT)?;
    let handle = Caller::new().create_handle(client)?;
    user::write_word(output, handle)
}

fn service_name(output: u32, handle: u32) -> Result<(), ResultCode> {
    let caller = Caller::new();
    let object = caller.process().handle_table().object(handle);
    let object = object.ok_or(ResultCode::INVALID_HANDLE)?;
    let object = object.get();
    let session = match object.downcast::<ServerSession>() {
        Some(server) => server.parent(),
        None => object
            .downcast::<ClientSession>()
            .and_then(Object::<ClientSession>::parent),
    };
    let info = session.and_then(|session| session::info_of(session.address()));
    let info = info.ok_or(ResultCode::INVALID_HANDLE)?;
    user::write(output, info.name.with_zero())
}
