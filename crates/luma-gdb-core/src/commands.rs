// SPDX-License-Identifier: MIT OR GPL-2.0-or-later
// Copyright (C) 2016-2020 Aurora Wright, TuxSH
//! Commands that the user enters after `monitor`.

use core::fmt::Write;

use ctru_sys::ResultCode;
use ctru_sys::svc::ThreadContextFlags;

use crate::breakpoints::{ARM_BREAKPOINT, THUMB_BREAKPOINT};
use crate::context::Session;
use crate::packet::{CONTENT_SIZE, Output, Reply};
use crate::platform::Platform;
use crate::registers::{CPSR, IS_THUMB, PC, R0, R12};
use crate::request::{Base, Request, is_space};
use crate::text::until_zero;
use crate::{Errno, HandleDescription};

const INVALID_PROCESS: &str = "Invalid process (wtf?)\n";
const INVALID_HANDLE: &str = "Invalid handle.\n";
const INVALID_THREAD: &str = "Invalid or running thread.\n";

/// Room for all handles that a process can have.
const HANDLES: usize = 0x100;

/// Offset of the command buffer in the thread local storage.
const COMMAND_BUFFER: u32 = 0x80;

/// The supervisor call with this number sends a request to a service.
const SEND_SYNC_REQUEST: u32 = 0x32;
const ARM_CALL: u32 = 0xef00_0000;
const THUMB_CALL: u32 = 0xdf00;
/// Calls with this number take the real one from r12.
const INDIRECT_CALL: u32 = 0xfe;

/// Reads one number, with nothing but spaces after it.
fn single_number(request: Request<'_>) -> Result<u32, Errno> {
    let (value, len) = request
        .number(Base::Any, u32::MAX.into())
        .ok_or(Errno::Malformed)?;
    let mut rest = request.text()[len..].iter();
    if request.is_empty() || !rest.all(|&byte| is_space(byte)) {
        return Err(Errno::Malformed);
    }
    Ok(value as u32)
}

impl<P: Platform> Session<'_, P> {
    /// `qRcmd` runs a command. Its text comes as hexadecimal digits.
    #[doc(alias = "GDB_HandleQueryRcmd")]
    pub fn query_command(&mut self, request: Request<'_>) -> Reply {
        let digits = request.text();
        let size = digits.len() / 2;
        // There is always a zero after the command.
        let mut command = [0; CONTENT_SIZE / 2 + 1];
        if digits.is_empty()
            || !digits.len().is_multiple_of(2)
            || request.decode_hex(&mut command[..size]) != size
        {
            return self.reply_error(Errno::Malformed);
        }
        let command = Request::new(&command, size);
        let (name, rest) = command.split(is_space);
        let mut arguments = rest.unwrap_or(command.skip(name.len()));
        while is_space(arguments.at(0)) {
            arguments = arguments.skip(1);
        }

        match name {
            b"convertvatopa" => self.convert_address(arguments),
            b"syncrequestinfo" => self.show_sync_request(arguments),
            b"translatehandle" => self.show_handle(arguments),
            b"listallhandles" => self.list_handles(arguments),
            b"getmmuconfig" => self.show_tables(arguments),
            b"getmemregions" => self.show_memory_map(),
            b"flushcaches" => self.flush_caches(arguments),
            b"toggleextmemaccess" => self.toggle_system_memory(),
            b"catchsvc" => self.catch_syscalls(arguments),
            b"getthreadpriority" => self.show_priority(),
            _ => self.reply_text("Unrecognized command.\n"),
        }
    }

    fn reply_text(&mut self, text: &str) -> Reply {
        self.reply_output(|output| output.write_str(text))
    }

    fn reply_code(&mut self, code: ResultCode) -> Reply {
        self.reply_output(|output| writeln!(output, "An error occured: {:08X}", code.0))
    }

    #[doc(alias = "GDB_HandleRemoteCommandConvertVAToPA")]
    fn convert_address(&mut self, arguments: Request<'_>) -> Reply {
        /// From here on, all processes see the same.
        const SYSTEM: u32 = 0x4000_0000;
        /// Lets the kernel cache what it reads from there.
        const MIRROR: u32 = 1 << 31;

        let number = arguments.number(Base::Any, u32::MAX.into());
        let Some((address, _)) = number.filter(|_| !arguments.is_empty()) else {
            return self.reply_error(Errno::Malformed);
        };
        let address = address as u32;
        let physical = if address >= SYSTEM {
            self.platform.physical_address(address).unwrap_or(0)
        } else {
            let Ok(process) = self.platform.open_process(self.process) else {
                return self.reply_text(INVALID_PROCESS);
            };
            match self.platform.physical_address_in(&process, address) {
                Ok(physical) => physical,
                Err(code) => return self.reply_code(code),
            }
        };
        let mirror = physical | MIRROR;
        self.reply_output(|output| {
            writeln!(
                output,
                "va: 0x{address:08X}, pa: 0x{physical:08X}, b31: 0x{mirror:08X}"
            )
        })
    }

    /// Tells which service the selected thread waits for.
    #[doc(alias = "GDB_HandleRemoteCommandSyncRequestInfo")]
    fn show_sync_request(&mut self, arguments: Request<'_>) -> Reply {
        if !arguments.is_empty() {
            return self.reply_error(Errno::Malformed);
        }
        let thread = self.select_thread();
        if thread == 0 {
            return self.reply_text("Cannot run this command without a selected thread.\n");
        }
        match self.sync_request(thread) {
            Ok((name, header, address)) => self.reply_output(|output| {
                output.push(until_zero(&name))?;
                writeln!(output, " 0x{header:x}, 0x{address:08x}")
            }),
            Err(message) => self.reply_text(message),
        }
    }

    /// Name of the service, first word of the request and address of the request.
    fn sync_request(&self, thread: u32) -> Result<([u8; 12], u32, u32), &'static str> {
        let process = self.platform.open_process(self.process);
        let process = process.map_err(|_| INVALID_PROCESS)?;
        let registers = self.registers(thread, ThreadContextFlags::CPU_REGS);
        let registers = registers.map_err(|_| INVALID_THREAD)?;
        let local_storage = self.threads.local_storage(thread).ok_or(INVALID_THREAD)?;
        let address = local_storage.wrapping_add(COMMAND_BUFFER);
        let header = self.read_word(address, 4).ok_or(INVALID_THREAD)?;

        let is_thumb = registers[CPSR] & IS_THUMB != 0;
        let (size, breakpoint, call) = if is_thumb {
            (2, THUMB_BREAKPOINT, THUMB_CALL)
        } else {
            (4, ARM_BREAKPOINT, ARM_CALL)
        };
        let mut instruction = self.read_word(registers[PC], size);
        if instruction == Some(breakpoint) {
            instruction = self.breakpoints.instruction(registers[PC]).or(instruction);
        }
        let is_request = instruction == Some(call | SEND_SYNC_REQUEST)
            || (instruction == Some(call | INDIRECT_CALL) && registers[R12] == SEND_SYNC_REQUEST);
        if !is_request {
            return Err(
                "The selected thread is not currently performing a sync request (svc 0x32).\n",
            );
        }
        let session = self.platform.copy_handle(&process, registers[R0]);
        let session = session.map_err(|_| INVALID_HANDLE)?;
        Ok((self.platform.service_name(&session), header, address))
    }

    fn read_word(&self, address: u32, size: usize) -> Option<u32> {
        let mut bytes = [0; 4];
        let debug = self.debug().ok()?;
        self.platform
            .read_memory(debug, address, &mut bytes[..size])
            .ok()?;
        Some(u32::from_le_bytes(bytes))
    }

    #[doc(alias = "GDB_HandleRemoteCommandTranslateHandle")]
    fn show_handle(&mut self, arguments: Request<'_>) -> Reply {
        let handle = match single_number(arguments) {
            Ok(handle) => handle,
            Err(error) => return self.reply_error(error),
        };
        let Ok(process) = self.platform.open_process(self.process) else {
            return self.reply_text(INVALID_PROCESS);
        };
        let Ok(handle) = self.platform.copy_handle(&process, handle) else {
            return self.reply_text(INVALID_HANDLE);
        };
        let description = self.platform.describe_handle(&handle);
        self.reply_output(|output| write_handle(output, &description))
    }

    #[doc(alias = "GDB_HandleRemoteCommandListAllHandles")]
    fn list_handles(&mut self, arguments: Request<'_>) -> Reply {
        /// The original ends the list here.
        const LAST_START: usize = 512 - 20;

        let class_token = if arguments.is_empty() {
            Ok(0)
        } else {
            single_number(arguments)
        };
        let class_token = match class_token {
            Ok(class_token) => class_token,
            Err(error) => return self.reply_error(error),
        };
        let Ok(process) = self.platform.open_process(self.process) else {
            return self.reply_text(INVALID_PROCESS);
        };
        let mut handles = [0; HANDLES];
        let count = self
            .platform
            .process_handles(&process, class_token, &mut handles);
        let handles = match count {
            Ok(0) => return self.reply_text("Process has no handles ?\n"),
            Ok(count) => &handles[..count.min(HANDLES)],
            Err(code) => return self.reply_code(code),
        };
        self.reply_output(|output| {
            writeln!(output, "Found {} handles.", handles.len())?;
            for (index, handle) in handles.iter().enumerate() {
                if output.len() >= LAST_START {
                    break;
                }
                let is_first = index % 8 == 0;
                let separator = if is_first { "" } else { ", " };
                write!(output, "{separator}0x{handle:08X}")?;
                if index % 8 == 7 {
                    output.write_str("\n")?;
                }
            }
            Ok(())
        })
    }

    #[doc(alias = "GDB_HandleRemoteCommandGetMmuConfig")]
    fn show_tables(&mut self, arguments: Request<'_>) -> Reply {
        if !arguments.is_empty() {
            return self.reply_error(Errno::Malformed);
        }
        let platform = self.platform;
        let Ok(process) = platform.open_process(self.process) else {
            return self.reply_text(INVALID_PROCESS);
        };
        self.reply_output(|output| {
            writeln!(output, "TTBCR = {}", platform.table_control())?;
            writeln!(output, "TTBR0 = 0x{:08x}", platform.process_table(&process))?;
            output.write_str("TTBR1 =")?;
            for core in 0..platform.cores() {
                let separator = if core == 0 { "" } else { " /" };
                write!(output, "{separator} 0x{:08x}", platform.kernel_table(core))?;
            }
            output.write_str("\n")
        })
    }

    #[doc(alias = "GDB_HandleRemoteCommandGetMemRegions")]
    fn show_memory_map(&mut self) -> Reply {
        let platform = self.platform;
        let Ok(process) = platform.open_process(self.process) else {
            return self.reply_text(INVALID_PROCESS);
        };
        self.reply_output(|output| platform.write_memory_map(&process, CONTENT_SIZE / 2, output))
    }

    #[doc(alias = "GDB_HandleRemoteCommandFlushCaches")]
    fn flush_caches(&mut self, arguments: Request<'_>) -> Reply {
        if !arguments.is_empty() {
            return self.reply_error(Errno::Malformed);
        }
        self.platform.flush_caches();
        self.reply_ok()
    }

    #[doc(alias = "GDB_HandleRemoteCommandToggleExternalMemoryAccess")]
    fn toggle_system_memory(&mut self) -> Reply {
        self.has_system_memory = !self.has_system_memory;
        self.reply_text(if self.has_system_memory {
            "External memory access enabled successfully.\n"
        } else {
            "External memory access disabled successfully.\n"
        })
    }

    #[doc(alias = "GDB_HandleRemoteCommandGetThreadPriority")]
    fn show_priority(&mut self) -> Reply {
        let thread = self.selected_thread as i32;
        let priority = self.thread_priority(self.selected_thread);
        self.reply_output(|output| writeln!(output, "Thread ({thread}) priority: 0x{priority:02X}"))
    }

    /// Selects the supervisor calls that the process stops at: `0` for none, `1` for all, or a
    /// list after `1`. `QCatchSyscalls` does the same.
    #[doc(alias("GDB_HandleQueryCatchSyscalls", "GDB_HandleRemoteCommandCatchSvc"))]
    pub fn catch_syscalls(&mut self, request: Request<'_>) -> Reply {
        let mask = match (request.at(0), request.at(1)) {
            (b'0', _) => Ok(None),
            (b'1', b';') => parse_syscalls(request.skip(2)).map(Some),
            (b'1', _) => Ok(Some([u32::MAX; 8])),
            _ => Err(Errno::Malformed),
        };
        let result = mask.and_then(|mask| {
            self.platform
                .set_syscall_mask(self.process, mask.as_ref())
                .map_err(|_| Errno::NotPermitted)
        });
        self.reply_result(result)
    }
}

fn parse_syscalls(mut request: Request<'_>) -> Result<[u32; 8], Errno> {
    /// Calls from here on are for debuggers.
    const END: u32 = 0xfe;

    let mut mask = [0; 8];
    loop {
        let ([call], rest) = request.hex(b';').ok_or(Errno::Malformed)?;
        if call < END {
            mask[(call / 32) as usize] |= 1 << (31 - call % 32);
        }
        if rest.is_empty() {
            return Ok(mask);
        }
        request = rest.skip(1);
    }
}

fn write_handle(output: &mut Output<'_>, handle: &HandleDescription) -> core::fmt::Result {
    let references = handle.references;
    let plural = if references == 1 { "" } else { "s" };
    let service = until_zero(&handle.service);

    output.write_str("(")?;
    output.push(until_zero(&handle.class))?;
    write!(output, " *)0x{:08x} /* ", handle.address)?;
    if !service.is_empty() {
        output.push(service)?;
        write!(output, " handle, {references} reference{plural}")?;
    } else if let Some(name) = &handle.process {
        output.write_str("process: ")?;
        output.push(until_zero(name))?;
        write!(output, ", {references} reference{plural}")?;
    } else {
        write!(output, "{references} reference{plural}")?;
        if let Some(name) = &handle.owner {
            output.write_str(" owner: ")?;
            output.push(until_zero(name))?;
        }
    }
    output.write_str(" */\n")
}
