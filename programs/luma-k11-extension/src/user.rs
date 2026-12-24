// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2020 Aurora Wright, TuxSH
//! Memory of the program that makes a supervisor call.

use core::ptr;

use luma_k11::result::ResultCode;
use luma_k11::session::ServiceName;

use crate::kernel::call;

/// Copies to an address that the program can write to.
pub fn write(address: u32, bytes: &[u8]) -> Result<(), ResultCode> {
    // SAFETY: the kernel checks the address with the rights of the program.
    let is_done = unsafe { call::copy_to_user(address, bytes.as_ptr(), bytes.len() as u32) };
    is_done.then_some(()).ok_or(ResultCode::INVALID_ADDRESS)
}

pub fn write_word(address: u32, value: u32) -> Result<(), ResultCode> {
    // SAFETY: as above.
    let is_done = unsafe { call::copy_words_to_user(address, &value, 4) };
    is_done.then_some(()).ok_or(ResultCode::INVALID_ADDRESS)
}

pub fn read_words<const N: usize>(address: u32) -> Result<[u32; N], ResultCode> {
    let mut words = [0; N];
    // SAFETY: as above, and the array has as many bytes.
    let is_done = unsafe { call::copy_from_user(words.as_mut_ptr().cast(), address, 4 * N as u32) };
    is_done.then_some(words).ok_or(ResultCode::INVALID_ADDRESS)
}

/// Reads the name of a service or port.
pub fn read_name(address: u32) -> Result<ServiceName, ResultCode> {
    let mut name = [0; ServiceName::SIZE];
    // SAFETY: as above.
    let length =
        unsafe { call::copy_string_from_user(name.as_mut_ptr(), address, name.len() as u32) };
    if length < 0 {
        Err(ResultCode::INVALID_NAME_ADDRESS)
    } else if length as usize == name.len() && name[ServiceName::SIZE - 1] != 0 {
        Err(ResultCode::NAME_TOO_LONG)
    } else {
        Ok(ServiceName::new(&name))
    }
}

/// Writes with the rights of the kernel, as some of the calls have always done. A wrong address ends
/// in the crash screen.
///
/// # Safety
///
/// The program vouches for the address. It can run any code in the kernel anyway.
pub unsafe fn write_unchecked<T>(address: u32, value: T) {
    let pointer: *mut T = ptr::with_exposed_provenance_mut(address as usize);
    // SAFETY: forwarded to the caller.
    unsafe { pointer.write_volatile(value) };
}
