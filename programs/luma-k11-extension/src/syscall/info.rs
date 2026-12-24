// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! `GetHandleInfo`, `GetSystemInfo`, `GetProcessInfo` and `GetThreadInfo` with more types.

use luma_abi::svc::{
    HandleInfo, New3dsInfo, ProcessInfo, THREAD_INFO_LOCAL_STORAGE, system_info_type,
};
use luma_k11::objects::{Debug, RegionDescriptor};
use luma_k11::result::ResultCode;
use luma_k11::system_info::{RuntimeInfo, cfw_info};

use crate::cpu;
use crate::kernel::{call, kernel};
use crate::object::{
    AnyReference, CURRENT_PROCESS, CURRENT_THREAD, Caller, Object, Process, field,
};
use crate::scheduler::title_id;
use crate::start::{extension_size, parameters};

use super::state;

type Answer = Result<i64, ResultCode>;

/// Entry that returns a 64-bit value in r1 and r2. The first argument of the function is a pointer
/// to it. The value is zero after an error.
macro_rules! info_entry {
    ($name:ident => $function:path) => {
        #[unsafe(naked)]
        pub unsafe extern "C" fn $name() {
            core::arch::naked_asm!(
                "push {{r12, lr}}",
                "mov r0, #0",
                "mov r3, #0",
                "push {{r0, r3}}",
                "mov r0, sp",
                "bl {}",
                "pop {{r1, r2, r12, pc}}",
                sym $function,
            )
        }
    };
}

info_entry!(handle_info_entry => handle_info);
info_entry!(system_info_entry => system_info);
info_entry!(process_info_entry => process_info);
info_entry!(thread_info_entry => thread_info);

fn store(output: &mut i64, answer: Answer) -> ResultCode {
    answer.map(|value| *output = value).into()
}

#[doc(alias = "GetHandleInfoHook")]
extern "C" fn handle_info(output: &mut i64, handle: u32, kind: u32) -> ResultCode {
    if kind < HandleInfo::ContextId as u32 {
        // SAFETY: the output is writable.
        return unsafe { call::handle_info(output, handle, kind) };
    }
    store(
        output,
        added_handle_info(handle, HandleInfo::from_raw(kind)),
    )
}

fn added_handle_info(handle: u32, kind: Option<HandleInfo>) -> Answer {
    let caller = Caller::new();
    let object: AnyReference = if handle == CURRENT_PROCESS {
        caller.process().to_reference().into()
    } else {
        let table = caller.process().handle_table();
        table.object(handle).ok_or(ResultCode::INVALID_HANDLE)?
    };
    let object = object.get();
    match kind.ok_or(ResultCode::NOT_IMPLEMENTED)? {
        HandleInfo::ContextId => {
            let process = match object.downcast::<Debug>() {
                Some(debug) => {
                    let owner = field!(debug, owner);
                    // SAFETY: a debug object keeps its process alive.
                    unsafe { Object::new(owner) }
                }
                None => object.downcast::<Process>(),
            };
            Ok(process.map_or(-1, |process| process.context_id().into()))
        }
        HandleInfo::ClassToken => Ok(object.class().flags.into()),
        HandleInfo::Owner => {
            let owner = object.owner().ok_or(ResultCode::INVALID_HANDLE)?;
            caller.create_handle(owner.as_auto_object()).map(i64::from)
        }
    }
}

/// Errors of the kernel get lost here, as they have always done.
#[doc(alias = "GetSystemInfoHook")]
extern "C" fn system_info(output: &mut i64, kind: u32, parameter: u32) -> ResultCode {
    let answer = match kind {
        system_info_type::CFW => cfw_info(parameter, &parameters().info, &runtime_info()),
        system_info_type::NEW_3DS => new_3ds_info(parameter),
        system_info_type::MMU => mmu_info(parameter),
        system_info_type::EMULATOR => return ResultCode(1),
        _ => {
            // SAFETY: the output is writable.
            unsafe { call::system_info(output, kind, parameter) };
            return ResultCode::SUCCESS;
        }
    };
    store(output, answer.ok_or(ResultCode::NOT_IMPLEMENTED))
}

fn runtime_info() -> RuntimeInfo {
    // SAFETY: the allocator of the kernel never goes away, and it starts with this region.
    let application = unsafe { Object::<RegionDescriptor>::new(kernel().symbols.fcram) };
    RuntimeInfo {
        led_brightness_override: state::led_brightness_override(),
        is_thread_redirection_disabled: state::is_thread_redirection_disabled(),
        application_memory_size: application.map_or(0, |region| field!(region, size)),
        extension_address: parameters().base_address,
        extension_size: extension_size(),
        stolen_system_memory: parameters().stolen_system_memory,
    }
}

fn new_3ds_info(parameter: u32) -> Option<i64> {
    const CLOCK_RATE: u32 = New3dsInfo::ClockRate as u32;
    const HIGHER_CLOCK_RATE: u32 = New3dsInfo::HigherClockRate as u32;
    const L2_CACHE_ENABLED: u32 = New3dsInfo::L2CacheEnabled as u32;
    const BASE_CLOCK: i64 = 268;
    if !kernel().is_new_3ds {
        return None;
    }
    match parameter {
        CLOCK_RATE => Some((i64::from(cpu::CPU_CLOCK.read() >> 1 & 3) + 1) * BASE_CLOCK),
        HIGHER_CLOCK_RATE => Some((i64::from(cpu::CPU_CONFIG.read() >> 2 & 1) + 2) * BASE_CLOCK),
        L2_CACHE_ENABLED => Some((cpu::L2_CACHE_CONTROL.read() & 1).into()),
        _ => None,
    }
}

fn mmu_info(parameter: u32) -> Option<i64> {
    let Some(core) = parameter.checked_sub(1) else {
        return Some(kernel().translation_control.into());
    };
    let tables = &parameters().mmu_tables;
    tables
        .get(..kernel().core_count as usize)?
        .get(core as usize)
        .map(|table| i64::from(*table))
}

#[doc(alias = "GetProcessInfoHook")]
extern "C" fn process_info(output: &mut i64, process: u32, kind: u32) -> ResultCode {
    if kind < ProcessInfo::Name as u32 {
        // SAFETY: the output is writable.
        return unsafe { call::process_info(output, process, kind) };
    }
    store(
        output,
        added_process_info(process, ProcessInfo::from_raw(kind)),
    )
}

fn added_process_info(process: u32, kind: Option<ProcessInfo>) -> Answer {
    let process = Caller::new().process_by_handle(process)?;
    let process = process.get();
    let page_bytes = |count: u32| i64::from(count << 12);
    let value = match kind.ok_or(ResultCode::INVALID_ENUM_VALUE)? {
        ProcessInfo::Name => i64::from_le_bytes(field!(process.code_set(), name)),
        ProcessInfo::TitleId => title_id(process.code_set()) as i64,
        ProcessInfo::TextSize => page_bytes(field!(process.code_set(), text_pages)),
        ProcessInfo::RodataSize => page_bytes(field!(process.code_set(), rodata_pages)),
        ProcessInfo::DataSize => page_bytes(field!(process.code_set(), data_pages)),
        ProcessInfo::TextAddress => field!(process.code_set(), text.address).into(),
        ProcessInfo::RodataAddress => field!(process.code_set(), rodata.address).into(),
        ProcessInfo::DataAddress => field!(process.code_set(), data.address).into(),
        ProcessInfo::TranslationTableBase => {
            // The table is aligned to its size. The bits below have attributes.
            let size = 1u32 << (14 - (kernel().translation_control & 7));
            (process.translation_table_base() & !(size - 1)).into()
        }
        ProcessInfo::MmuTable => {
            let memory = process.memory();
            let table = cpu::uncached(cpu::physical_address(memory.mmu_table(), false));
            i64::from(table) << 32 | i64::from(memory.mmu_table_size())
        }
    };
    Ok(value)
}

#[doc(alias = "GetThreadInfoHook")]
extern "C" fn thread_info(output: &mut i64, thread: u32, kind: u32) -> ResultCode {
    if kind != THREAD_INFO_LOCAL_STORAGE {
        // SAFETY: the output is writable.
        return unsafe { call::thread_info(output, thread, kind) };
    }
    let caller = Caller::new();
    let reference = if thread == CURRENT_THREAD {
        Some(caller.thread().to_reference())
    } else {
        caller.process().handle_table().thread(thread)
    };
    let storage = reference.map(|thread| thread.get().local_storage().into());
    store(output, storage.ok_or(ResultCode::INVALID_HANDLE))
}
