// SPDX-License-Identifier: GPL-3.0-or-later
//! The `svc` instruction itself.

use ctru_sys::{Result, ResultCode};

/// Issues supervisor call `N` with `args` in r0 to r5 and returns the same registers.
///
/// # Safety
///
/// The arguments must satisfy the memory contract of the call.
#[cfg(target_os = "horizon")]
#[inline(always)]
pub(crate) unsafe fn raw<const N: u32>(args: [u32; 6]) -> [u32; 6] {
    let [mut r0, mut r1, mut r2, mut r3, mut r4, mut r5] = args;
    // SAFETY: the caller upholds the contract of the call. The registers of the FPU are listed
    // because `CustomBackdoor` runs any function.
    unsafe {
        core::arch::asm!(
            "svc {number}",
            number = const N,
            inout("r0") r0,
            inout("r1") r1,
            inout("r2") r2,
            inout("r3") r3,
            inout("r4") r4,
            inout("r5") r5,
            out("r12") _,
            out("lr") _,
            out("d0") _,
            out("d1") _,
            out("d2") _,
            out("d3") _,
            out("d4") _,
            out("d5") _,
            out("d6") _,
            out("d7") _,
        );
    }
    [r0, r1, r2, r3, r4, r5]
}

/// `MapProcessMemoryEx`, the only call with an argument in r6. The compiler keeps that register
/// for itself.
///
/// # Safety
///
/// See [`crate::map_process_memory`].
#[cfg(target_os = "horizon")]
#[inline(always)]
pub(crate) unsafe fn map_process_memory(args: [u32; 6], target: u32) -> u32 {
    let [mut r0, r1, r2, r3, r4, r5] = args;
    // SAFETY: the caller upholds the contract of the call. r6 has its old value afterwards.
    unsafe {
        core::arch::asm!(
            "mov {saved}, r6",
            "mov r6, {target}",
            "svc {number}",
            "mov r6, {saved}",
            number = const luma_abi::svc::number::MAP_PROCESS_MEMORY_EX,
            target = in(reg) target,
            saved = out(reg) _,
            inout("r0") r0,
            inout("r1") r1 => _,
            inout("r2") r2 => _,
            inout("r3") r3 => _,
            in("r4") r4,
            in("r5") r5,
            out("r12") _,
            out("lr") _,
        );
    }
    r0
}

/// # Safety
///
/// None. It never returns, because there is no kernel on the host.
#[cfg(not(target_os = "horizon"))]
pub(crate) unsafe fn raw<const N: u32>(_args: [u32; 6]) -> [u32; 6] {
    panic!("supervisor call {N:#04x} needs a 3DS")
}

/// # Safety
///
/// None. It never returns, because there is no kernel on the host.
#[cfg(not(target_os = "horizon"))]
pub(crate) unsafe fn map_process_memory(_args: [u32; 6], _target: u32) -> u32 {
    panic!("supervisor calls need a 3DS")
}

/// Like [`raw`], with r0 checked as a result code.
///
/// # Safety
///
/// See [`raw`].
#[inline(always)]
pub(crate) unsafe fn checked<const N: u32>(args: [u32; 6]) -> Result<[u32; 6]> {
    // SAFETY: forwarded to the caller.
    let registers = unsafe { raw::<N>(args) };
    ResultCode(registers[0] as i32).ok()?;
    Ok(registers)
}
