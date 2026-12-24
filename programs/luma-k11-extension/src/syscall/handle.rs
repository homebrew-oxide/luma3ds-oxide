// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2020 Aurora Wright, TuxSH
//! `CopyHandle` and `TranslateHandle`.

use luma_k11::result::ResultCode;

use crate::object::{AnyReference, CURRENT_PROCESS, CURRENT_THREAD, Caller};
use crate::user;

use super::with_output;

/// Gives the process `target` a handle to an object of the process `source`. Returns the handle in
/// r1.
#[doc(alias = "CopyHandle")]
pub extern "C" fn copy_handle(_unused: u32, target: u32, handle: u32, source: u32) -> u64 {
    let copy = || {
        let caller = Caller::new();
        let source = caller.process_by_handle(source)?;
        let target = caller.process_by_handle(target)?;
        let object = source.get().handle_table().object(handle);
        let object = object.ok_or(ResultCode::INVALID_HANDLE)?;
        target.get().handle_table().create_handle(object.get())
    };
    match copy() {
        Ok(handle) => with_output(ResultCode::SUCCESS, handle),
        Err(error) => with_output(error, 0),
    }
}

/// Writes the class name of an object to `class_name` and returns its address in r1.
///
/// The pseudo handle of the thread stands for the process as well, as it has always done.
#[doc(alias = "TranslateHandle")]
pub extern "C" fn translate_handle(_unused: u32, class_name: u32, handle: u32) -> u64 {
    let caller = Caller::new();
    let object: Option<AnyReference> = if matches!(handle, CURRENT_THREAD | CURRENT_PROCESS) {
        Some(caller.process().to_reference().into())
    } else {
        caller.process().handle_table().object(handle)
    };
    let Some(object) = object else {
        return with_output(ResultCode::INVALID_HANDLE, 0);
    };
    let object = object.get();
    let name = object.class_name().unwrap_or(c"KAutoObject");
    let result = user::write(class_name, name.to_bytes_with_nul());
    with_output(result.into(), object.address())
}
