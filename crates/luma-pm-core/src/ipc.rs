// SPDX-License-Identifier: MIT
// Copyright (c) 2016-2020 TuxSH
//! The commands of `pm:app` and `pm:dbg`.

use ctru_services::fs::ProgramInfo;
use ctru_sys::{RawHandle, ResultCode};

use crate::info;
use crate::{Manager, Result, System, firmlaunch, launch, monitor, reslimit, store, termination};

const INVALID_COMMAND: u32 = 0xD900_182F;
const INVALID_HEADER: u32 = 0xD900_1830;
const MOVE_ONE_HANDLE: u32 = 0x10;

const fn header(command: u32, normal: u32, translate: u32) -> u32 {
    command << 16 | normal << 6 | translate
}

/// The descriptor of a buffer that is mapped into the process, readable or writable.
const fn mapped(size: usize, access: u32) -> u32 {
    (size as u32) << 4 | access
}
const READ: u32 = 0xA;
const WRITE: u32 = 0xC;

fn code(result: Result) -> u32 {
    result.err().map_or(0, |code: ResultCode| code.0 as u32)
}

fn double(words: &[u32], at: usize) -> u64 {
    u64::from(words[at]) | u64::from(words[at + 1]) << 32
}

fn program_at(words: &[u32], at: usize) -> ProgramInfo {
    let raw: [u32; 4] = [words[at], words[at + 1], words[at + 2], words[at + 3]];
    bytemuck::pod_read_unaligned(bytemuck::bytes_of(&raw))
}

fn put_program(words: &mut [u32], program: &ProgramInfo) {
    bytemuck::bytes_of_mut::<[u32; 4]>((&mut words[..4]).try_into().expect("four words"))
        .copy_from_slice(bytemuck::bytes_of(program));
}

/// Answers one request of `pm:app`.
#[doc(alias = "pmAppHandleCommands")]
pub fn app_command(system: &impl System, manager: &Manager, words: &mut [u32; 64]) {
    let request = words[0];
    let command = request >> 16;
    let invalid = |words: &mut [u32; 64]| {
        words[0] = header(0, 1, 0);
        words[1] = INVALID_HEADER;
    };
    match command {
        1 => {
            let program = program_at(words, 1);
            let mut pid = 0;
            let flags = words[5];
            let result = launch::launch_title(system, manager, &mut pid, &program, flags, true);
            words[..3].copy_from_slice(&[header(1, 2, 0), code(result), pid]);
        }
        2 => {
            if request != header(2, 2, 2) || words[3] & 0xf != READ {
                return invalid(words);
            }
            let (size, address) = ((words[3] >> 4) as usize, words[4]);
            let result = firmlaunch::request(system, manager, words[1], address, size);
            words[..4].copy_from_slice(&[
                header(2, 1, 2),
                code(result),
                mapped(size, READ),
                address,
            ]);
        }
        3 => {
            let timeout = double(words, 1) as i64;
            let result = termination::terminate_application(system, manager, timeout);
            words[..2].copy_from_slice(&[header(3, 1, 0), code(result)]);
        }
        4 => {
            let (title, timeout) = (double(words, 1), double(words, 3) as i64);
            let result = termination::request_termination(system, manager, title, timeout, true);
            words[..2].copy_from_slice(&[header(4, 1, 0), code(result)]);
        }
        5 => {
            let (pid, timeout) = (words[1].into(), double(words, 2) as i64);
            let result = termination::request_termination(system, manager, pid, timeout, false);
            words[..2].copy_from_slice(&[header(5, 1, 0), code(result)]);
        }
        6 => {
            if request != header(6, 2, 2) || words[3] != 0x20 {
                return invalid(words);
            }
            let timeout = double(words, 1) as i64;
            let result = termination::prepare_for_reboot(system, manager, words[4], timeout);
            words[..2].copy_from_slice(&[header(6, 1, 0), code(result)]);
        }
        7 | 9 => {
            let access = if command == 7 { WRITE } else { READ };
            if request != header(command, 1, 2) || words[2] & 0xf != access {
                return invalid(words);
            }
            let (size, address) = ((words[2] >> 4) as usize, words[3]);
            if command == 7 {
                firmlaunch::parameters(system, address, size);
            } else {
                firmlaunch::set_parameters(system, address, size);
            }
            words[..4].copy_from_slice(&[header(command, 1, 2), 0, mapped(size, access), address]);
        }
        8 => {
            let program = program_at(words, 1);
            let flags = info::exheader_flags(system, manager, &program);
            let (result, core, system_flags) = match flags {
                Ok((core, flags)) => (0, bytemuck::cast(core), bytemuck::cast(flags)),
                Err(code) => (code.0 as u32, [0; 2], [0; 2]),
            };
            let [core_0, core_1]: [u32; 2] = core;
            let [flags_0, flags_1]: [u32; 2] = system_flags;
            words[..6].copy_from_slice(&[
                header(8, 5, 0),
                result,
                core_0,
                core_1,
                flags_0,
                flags_1,
            ]);
        }
        10 => {
            let result = reslimit::set_app_limit(
                system,
                manager,
                words[1],
                words[2],
                words[3],
                double(words, 4),
            );
            words[..2].copy_from_slice(&[header(10, 1, 0), code(result)]);
        }
        11 => {
            let limit = reslimit::app_limit(
                system,
                manager,
                words[1],
                words[2],
                words[3],
                double(words, 4),
            );
            let (result, value) = match limit {
                Ok(value) => (0, value as u64),
                Err(code) => (code.0 as u32, 0),
            };
            words[..4].copy_from_slice(&[
                header(11, 3, 0),
                result,
                value as u32,
                (value >> 32) as u32,
            ]);
        }
        12 => {
            monitor::unregister(system, double(words, 1));
            words[..2].copy_from_slice(&[header(12, 1, 0), 0]);
        }
        13 => {
            let (program, update) = (program_at(words, 1), program_at(words, 5));
            let result = launch::launch_update(system, manager, &program, &update, words[9]);
            // The original leaves the header of the request in place.
            words[1] = code(result);
        }
        _ => {
            words[0] = header(0, 1, 0);
            words[1] = INVALID_COMMAND;
        }
    }
}

/// Answers one request of `pm:dbg`. Only the command ID of the header is looked at.
#[doc(alias = "pmDbgHandleCommands")]
pub fn debug_command(system: &impl System, manager: &Manager, words: &mut [u32; 64]) {
    let command = words[0] >> 16;
    let mut debug = RawHandle::NULL;
    let result = match command {
        1 => {
            let program = program_at(words, 1);
            launch::launch_application_debug(system, manager, &mut debug, &program, words[5])
        }
        2 => {
            let program = program_at(words, 1);
            let result = launch::launch_application(system, manager, &program, words[5]);
            words[..2].copy_from_slice(&[header(2, 1, 0), code(result)]);
            return;
        }
        3 => launch::run_queued(system, &mut debug),
        // Additions of Luma3DS.
        0x100 => {
            let application = info::current_application(system);
            let (result, program, pid, flags) = match application {
                Ok((program, pid, flags)) => (0, program, pid, flags),
                Err(code) => (code.0 as u32, bytemuck::Zeroable::zeroed(), 0, 0),
            };
            words[..2].copy_from_slice(&[header(0x100, 7, 0), result]);
            put_program(&mut words[2..6], &program);
            words[6] = pid;
            words[7] = flags;
            return;
        }
        0x101 => {
            store(&manager.debug_next_application, words[1] != 0);
            words[..2].copy_from_slice(&[header(0x101, 1, 0), 0]);
            return;
        }
        0x102 => {
            let program = program_at(words, 1);
            launch::launch_title_debug(system, manager, &mut debug, &program, words[5])
        }
        _ => {
            words[..2].copy_from_slice(&[header(0, 1, 0), INVALID_COMMAND]);
            return;
        }
    };
    words[..4].copy_from_slice(&[
        header(command, 1, 2),
        code(result),
        MOVE_ONE_HANDLE,
        debug.0,
    ]);
}
