// SPDX-License-Identifier: MIT OR GPL-2.0-or-later
// Copyright (C) 2016-2020 Aurora Wright, TuxSH
//! What happens to a process, and commands that start, stop and end it.

use core::fmt::{self, Write};

use ctru_sys::ResultCode;
use ctru_sys::svc::{
    DebugEvent, DebugEventInfo, DebugThreadParameter, ExceptionDetails, ExceptionEvent,
    ExceptionEventType, ExitProcessReason, ExitThreadReason, StopPointType, SyscallInOutEvent,
    ThreadContextFlags,
};

use crate::Errno;
use crate::context::{Flags, LastEvent, Launch, ProcessEnd, Session, State};
use crate::packet::Reply;
use crate::platform::Platform;
use crate::registers::{CPSR, IS_THUMB, PC, numbered};
use crate::request::{Base, Request};
use crate::threads::{ALL_PROCESSES, from_client, to_client};
use crate::watchpoints::Access;

/// The kernel returns this for a process that has ended.
const HAS_ENDED: ResultCode = ResultCode(0xd8a0_2008_u32 as i32);

/// The bit in the flags of an event that stops the process.
const IS_BLOCKING: u32 = 1;

/// `PMLAUNCHFLAG_LOAD_DEPENDENCIES`.
const LOAD_DEPENDENCIES: u32 = 2;

const SIGINT: u8 = 2;
const SIGILL: u8 = 4;
const SIGTRAP: u8 = 5;
const SIGSEGV: u8 = 11;
const SIGSYS: u8 = 12;
const SIGTERM: u8 = 15;

/// What follows from a command.
pub(crate) enum Step {
    /// Nothing, it has been answered if it needs that.
    Done(Reply),
    /// The debugger lets go of the process, but the client stays. The context has to be unlocked
    /// for a moment before that.
    Detach(Then),
}

/// What to do once a process is detached.
pub(crate) enum Then {
    Done(Reply),
    Answer(Result<(), Errno>),
    Attach(u32),
    Run(Launch),
    Restart(Launch),
}

/// What an event led to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Outcome {
    /// There was no event, or the client could not be told.
    Nothing,
    /// The process runs on.
    Continued,
    /// The process waits for the client.
    Stopped,
    /// The process or the connection is gone.
    Ended,
}

impl<P: Platform> Session<'_, P> {
    /// Updates the context and corrects what the kernel tells.
    #[doc(alias = "GDB_PreprocessDebugEvent")]
    pub fn prepare_event(&mut self, mut info: DebugEventInfo) -> DebugEventInfo {
        match info.event {
            DebugEvent::AttachProcess(event) => self.process = event.process_id,
            DebugEvent::AttachThread(event) => {
                self.threads.add(info.thread_id, event.thread_local_storage);
            }
            DebugEvent::ExitThread(_) => self.threads.remove(info.thread_id),
            DebugEvent::ExitProcess(event) => {
                self.end = Some(match event.reason {
                    ExitProcessReason::EXIT => ProcessEnd::Exited,
                    _ => ProcessEnd::Terminated,
                });
            }
            // The kernel extension reports supervisor calls like this.
            DebugEvent::OutputString(event) if event.string_address >= 0xffff_fffe => {
                let syscall = SyscallInOutEvent {
                    clock_tick: 0,
                    syscall: event.string_size,
                };
                info.flags = IS_BLOCKING;
                info.event = if event.string_address == 0xffff_ffff {
                    DebugEvent::SyscallOut(syscall)
                } else {
                    DebugEvent::SyscallIn(syscall)
                };
            }
            DebugEvent::OutputString(event) if event.string_size == 0 => {
                self.fetch_hio(event.string_address);
            }
            DebugEvent::Exception(ExceptionEvent {
                kind: ExceptionEventType::UNDEFINED_INSTRUCTION,
                ..
            }) => self.correct_address(info.thread_id),
            _ => {}
        }
        info
    }

    /// The kernel reports the wrong address for undefined Thumb instructions.
    fn correct_address(&self, thread: u32) {
        let flags = ThreadContextFlags::CPU_SPRS;
        if let Ok(mut registers) = self.registers(thread, flags)
            && registers[CPSR] & IS_THUMB != 0
        {
            registers[PC] = registers[PC].wrapping_add(2);
            let _ = self.set_registers(thread, &registers, flags);
        }
    }

    /// Handles the next event of the process.
    #[doc(alias = "GDB_HandleDebugEvents")]
    pub fn handle_event(&mut self) -> Outcome {
        if self.state == State::Detaching {
            return Outcome::Nothing;
        }
        let info = self
            .debug()
            .and_then(|debug| self.platform.next_event(debug));
        let Ok(info) = info else {
            return Outcome::Nothing;
        };
        let info = self.prepare_event(info);
        let is_blocking = info.flags & IS_BLOCKING != 0;

        if !is_blocking || self.is_passing(&info.event) {
            let reply = self.stop_reply(&info);
            let has_ended = is_blocking && self.continue_event() == Err(HAS_ENDED);
            return if has_ended || reply.is_err() {
                Outcome::Ended
            } else {
                Outcome::Continued
            };
        }
        if self.end.is_some() {
            return Outcome::Ended;
        }
        self.last_event = LastEvent::Some(info);
        let reply = self.stop_reply(&info);
        self.flags -= Flags::CONTINUING;
        if reply.is_ok() {
            Outcome::Stopped
        } else {
            Outcome::Nothing
        }
    }

    /// Whether the process goes on without the client.
    fn is_passing(&self, event: &DebugEvent) -> bool {
        match event {
            DebugEvent::OutputString(_) => self.hio.is_none(),
            DebugEvent::AttachThread(event) => {
                event.creator_thread_id == 0 || !self.reports_threads
            }
            DebugEvent::ExitThread(event) => {
                event.reason.0 >= ExitThreadReason::EXIT_PROCESS.0 || !self.reports_threads
            }
            DebugEvent::AttachProcess(_) | DebugEvent::ExitProcess(_) => true,
            _ => false,
        }
    }

    /// Tells the client why the process stopped, if it wants to know.
    #[doc(alias = "GDB_SendStopReply")]
    fn stop_reply(&mut self, info: &DebugEventInfo) -> Reply {
        match info.event {
            DebugEvent::AttachThread(event) => {
                if self.flags.contains(Flags::ATTACHED_AT_START) && self.threads.created == 1 {
                    self.current_thread = info.thread_id;
                    self.reply_thread(SIGINT, format_args!(""))
                } else if event.creator_thread_id == 0 || !self.reports_threads {
                    Ok(0)
                } else {
                    self.current_thread = info.thread_id;
                    // The original leaves out the semicolon that belongs to the end.
                    self.reply(format_args!("T05create:"))
                }
            }
            DebugEvent::ExitThread(event) if self.reports_threads => {
                let signal = match event.reason {
                    ExitThreadReason::EXIT => 0,
                    ExitThreadReason::TERMINATE => SIGTERM,
                    _ => return Ok(0),
                };
                self.reply(format_args!("w{signal:02x};{:x}", info.thread_id))
            }
            DebugEvent::ExitProcess(event) => self.reply_end(match event.reason {
                ExitProcessReason::EXIT => ProcessEnd::Exited,
                _ => ProcessEnd::Terminated,
            }),
            DebugEvent::Exception(event) => self.reply_exception(info.thread_id, &event),
            DebugEvent::SyscallIn(event) => {
                self.current_thread = info.thread_id;
                let reason = format_args!("syscall_entry:{:02x};", event.syscall);
                self.reply_thread(SIGTRAP, reason)
            }
            DebugEvent::SyscallOut(event) => {
                self.current_thread = info.thread_id;
                let reason = format_args!("syscall_return:{:02x};", event.syscall);
                self.reply_thread(SIGTRAP, reason)
            }
            DebugEvent::OutputString(_) if self.hio.is_some() => self.send_hio(),
            DebugEvent::OutputString(event) => {
                self.print_memory(event.string_address, event.string_size);
                Ok(0)
            }
            _ => Ok(0),
        }
    }

    fn reply_exception(&mut self, thread: u32, event: &ExceptionEvent) -> Reply {
        let signal = match event.kind {
            ExceptionEventType::UNDEFINED_INSTRUCTION => SIGILL,
            ExceptionEventType::UNDEFINED_SYSCALL => SIGSYS,
            ExceptionEventType::PREFETCH_ABORT
            | ExceptionEventType::DATA_ABORT
            | ExceptionEventType::UNALIGNED_DATA_ACCESS => SIGSEGV,
            ExceptionEventType::USER_BREAK => SIGINT,
            ExceptionEventType::ATTACH_BREAK => {
                if self.current_thread == 0 {
                    self.current_thread = self.best_thread(self.threads.ids()).unwrap_or(0);
                }
                return self.reply_known_thread(0);
            }
            ExceptionEventType::STOP_POINT => return self.reply_stop_point(thread, event),
            ExceptionEventType::DEBUGGER_BREAK => {
                self.choose_thread(event);
                return self.reply_known_thread(SIGINT);
            }
            _ => return Ok(0),
        };
        self.current_thread = thread;
        self.reply_thread(signal, format_args!(""))
    }

    /// Finds the thread to show after the debugger stopped the process.
    fn choose_thread(&mut self, event: &ExceptionEvent) {
        let ExceptionDetails::DebuggerBreak(event) = event.details else {
            return;
        };
        let running = event.thread_ids.into_iter().filter(|&thread| thread > 0);
        let thread = self
            .best_thread(running.map(|thread| thread as u32))
            .or_else(|| self.best_thread(self.threads.ids()))
            .unwrap_or(0);
        // If all threads sleep, the client keeps the one that it had.
        if self.current_thread == 0 || self.is_running(thread) {
            self.current_thread = thread;
        }
    }

    fn reply_stop_point(&mut self, thread: u32, event: &ExceptionEvent) -> Reply {
        self.current_thread = thread;
        let ExceptionDetails::StopPoint(event) = event.details else {
            return Ok(0);
        };
        match event.kind {
            StopPointType::SVC_FF | StopPointType::BREAKPOINT => {
                self.reply_thread(SIGTRAP, format_args!("swbreak:;"))
            }
            StopPointType::WATCHPOINT => {
                let address = event.fault_information;
                let access = self
                    .server
                    .watchpoints
                    .lock()
                    .access(self.debug_id(), address);
                let kind = match access {
                    Access::None => {
                        let _ = self.print("Warning: unknown watchpoint encountered!\n");
                        ""
                    }
                    Access::Read => "r",
                    Access::Write => "",
                    Access::Any => "a",
                };
                self.reply_thread(SIGTRAP, format_args!("{kind}watch:{address:08x};"))
            }
            _ => Ok(0),
        }
    }

    fn reply_known_thread(&mut self, signal: u8) -> Reply {
        if self.current_thread == 0 {
            self.reply(format_args!("S{signal:02x}"))
        } else {
            self.reply_thread(signal, format_args!(""))
        }
    }

    /// Reports the current thread with its registers.
    #[doc(alias = "GDB_ParseCommonThreadInfo")]
    fn reply_thread(&mut self, signal: u8, reason: fmt::Arguments<'_>) -> Reply {
        let thread = self.current_thread;
        let id = self.thread_id(thread);
        let registers = self.registers(thread, ThreadContextFlags::ALL);
        let core = self.thread_parameter(thread, DebugThreadParameter::CreatorProcessor);
        self.reply_with(|packet| {
            write!(packet, "T{signal:02x}thread:{id};")?;
            if let Ok(registers) = &registers {
                if let Some(core) = core {
                    write!(packet, "core:{core:x};")?;
                }
                for (number, bytes, len) in numbered(registers) {
                    write!(packet, "{number:x}:")?;
                    packet.push_hex(&bytes[..len])?;
                    packet.push(b";")?;
                }
            }
            packet.write_fmt(reason)
        })
    }

    fn reply_end(&mut self, end: ProcessEnd) -> Reply {
        let status = match end {
            ProcessEnd::Exited => "W00",
            ProcessEnd::Terminated => "X0f",
        };
        if self.has_process_ids && self.state == State::Attached {
            let process = to_client(self.process);
            self.reply(format_args!("{status};process:{process:x}"))
        } else {
            self.reply(format_args!("{status}"))
        }
    }

    /// `?` asks why the process stopped.
    #[doc(alias = "GDB_HandleGetStopReason")]
    pub fn query_stop_reason(&mut self) -> Reply {
        match (self.end, self.debug.is_some(), self.last_event.get()) {
            (Some(end), _, _) => self.reply_end(end),
            (None, false, _) => self.reply_end(ProcessEnd::Exited),
            (None, true, Some(event)) => self.stop_reply(&event),
            (None, true, None) => Ok(0),
        }
    }

    /// Control and C stop the process.
    #[doc(alias = "GDB_HandleBreak")]
    pub fn handle_break(&mut self) {
        if self.flags.contains(Flags::CONTINUING) {
            self.flags -= Flags::CONTINUING;
        } else {
            let _ = self.reply(format_args!("S{SIGINT:02x}"));
        }
    }

    /// Lets the process run until something happens to it.
    #[doc(alias = "GDB_ContinueExecution")]
    pub fn continue_process(&mut self) {
        self.selected_thread = 0;
        self.thread_to_continue = 0;
        let _ = self.continue_event();
        self.flags |= Flags::CONTINUING;
    }

    /// `c` and `C` continue. The kernel can only do that for all threads, so for any other one than
    /// the current thread this only looks as if.
    #[doc(alias = "GDB_HandleContinue")]
    pub fn handle_continue(&mut self, request: Request<'_>) -> Reply {
        let thread = self.current_thread;
        if self.thread_to_continue != 0 && self.thread_to_continue != thread {
            return Ok(0);
        }
        let has_signal = request.at(0) == b'C';
        let request = request.skip(1);
        // The original does not accept an address after a signal.
        if has_signal && (request.at(0) == 0 || request.at(1) == 0 || request.at(2) == b';') {
            return self.reply_error(Errno::Malformed);
        }
        if !has_signal && !request.is_empty() && thread != 0 {
            // It also skips the first digits of an address without a signal.
            let Some(([address], _)) = request.skip(3).hex(0) else {
                return self.reply_error(Errno::Malformed);
            };
            let flags = ThreadContextFlags::CPU_SPRS;
            if let Ok(mut registers) = self.registers(thread, flags) {
                registers[PC] = address;
                let _ = self.set_registers(thread, &registers, flags);
            }
        }
        self.continue_process();
        Ok(0)
    }

    /// `vCont` continues some threads. Without the current one, nothing happens.
    #[doc(alias = "GDB_HandleVerboseContinue")]
    pub fn handle_continue_threads(&mut self, mut request: Request<'_>) -> Reply {
        let mut is_continued = self.current_thread == 0;
        while !request.is_empty() {
            let len = match request.at(0) {
                b'c' => 1,
                b'C' => 3,
                _ => return self.reply_error(Errno::NotPermitted),
            };
            request = request.skip(len);
            if request.at(0) != b':' {
                is_continued = true;
                break;
            }
            request = request.skip(1);
            let Some((process, thread, rest)) = self.parse_thread(request, b';') else {
                return self.reply_error(Errno::Malformed);
            };
            if process != ALL_PROCESSES && process != self.process {
                return self.reply_error(Errno::NotPermitted);
            }
            if thread == 0 || thread == self.current_thread {
                is_continued = true;
                break;
            }
            // After the last thread, the original reads its ID as the next action.
            if !rest.is_empty() {
                request = rest.skip(1);
            }
        }
        if is_continued {
            self.continue_process();
        }
        Ok(0)
    }

    /// Checks that a packet means the debugged process.
    fn check_process(&self, request: Request<'_>) -> Result<(), Errno> {
        let ([process], _) = request.hex(0).ok_or(Errno::Malformed)?;
        if from_client(process) != self.process {
            return Err(Errno::NotPermitted);
        }
        Ok(())
    }

    /// Lets go of the process now if the client stays, or when the connection is closed.
    fn start_detaching(&mut self, reply: Option<Reply>) -> Step {
        self.state = State::Detaching;
        if self.flags.contains(Flags::EXTENDED_REMOTE) {
            Step::Detach(reply.map_or(Then::Answer(Ok(())), Then::Done))
        } else {
            Step::Done(reply.unwrap_or_else(|| self.reply_ok()))
        }
    }

    /// `D` lets the process run without a debugger.
    #[doc(alias = "GDB_HandleDetach")]
    pub fn handle_detach(&mut self, request: Request<'_>) -> Step {
        if self.has_process_ids {
            let result = if request.at(0) == b';' {
                self.check_process(request.skip(1))
            } else {
                Err(Errno::Malformed)
            };
            if let Err(error) = result {
                return Step::Done(self.reply_error(error));
            }
        }
        self.start_detaching(None)
    }

    /// `k` ends the process.
    #[doc(alias = "GDB_HandleKill")]
    pub fn handle_kill(&mut self) -> Step {
        self.flags |= Flags::TERMINATE;
        self.start_detaching(Some(Ok(0)))
    }

    /// `vKill` does the same, with an answer.
    #[doc(alias = "GDB_HandleVerboseKill")]
    pub fn handle_kill_process(&mut self, request: Request<'_>) -> Step {
        if self.has_process_ids
            && let Err(error) = self.check_process(request)
        {
            return Step::Done(self.reply_error(error));
        }
        let reply = self.reply_ok();
        self.flags |= Flags::TERMINATE;
        self.start_detaching(Some(reply))
    }

    /// Starts to debug something. The original forgets the process that the client already has, which
    /// then stands still for good, and writes the instructions below its breakpoints into the next
    /// one. So let go of it before.
    fn replace_process(&mut self, then: Then) -> Step {
        if self.debug.is_some() {
            Step::Detach(then)
        } else {
            self.finish_detaching(then)
        }
    }

    fn report_start(&mut self, result: ctru_sys::Result) -> Step {
        match (result, self.last_event.get()) {
            (Ok(()), Some(event)) => Step::Done(self.stop_reply(&event)),
            (Ok(()), None) => Step::Done(Ok(0)),
            (Err(_), _) => Step::Detach(Then::Answer(Err(Errno::NotPermitted))),
        }
    }

    /// `vAttach` starts to debug a process.
    #[doc(alias = "GDB_HandleVerboseAttach")]
    pub fn handle_attach(&mut self, request: Request<'_>) -> Step {
        if !self.flags.contains(Flags::EXTENDED_REMOTE) {
            return Step::Done(self.reply_error(Errno::NotPermitted));
        }
        let Some(([process], _)) = request.hex(0) else {
            return Step::Done(self.reply_error(Errno::Malformed));
        };
        self.replace_process(Then::Attach(from_client(process)))
    }

    /// `vRun` starts a program.
    #[doc(alias = "GDB_HandleVerboseRun")]
    pub fn handle_run(&mut self, request: Request<'_>) -> Step {
        if !self.flags.contains(Flags::EXTENDED_REMOTE) {
            return Step::Done(self.reply_error(Errno::NotPermitted));
        }
        match parse_launch(request) {
            Ok(launch) => self.replace_process(Then::Run(launch)),
            Err(error) => Step::Done(self.reply_error(error)),
        }
    }

    /// `R` starts the program again.
    #[doc(alias = "GDB_HandleRestart")]
    pub fn handle_restart(&mut self) -> Step {
        let needed = Flags::EXTENDED_REMOTE | Flags::CREATED;
        let launch = self.launch.filter(|_| self.flags.contains(needed));
        let Some(launch) = launch else {
            return Step::Done(self.reply_error(Errno::NotPermitted));
        };
        self.flags |= Flags::TERMINATE;
        Step::Detach(Then::Restart(launch))
    }

    /// Goes on after the process was detached.
    pub fn finish_detaching(&mut self, then: Then) -> Step {
        Step::Done(match then {
            Then::Done(reply) => reply,
            Then::Answer(result) => self.reply_result(result),
            Then::Attach(process) => {
                self.process = process;
                let result = self.attach();
                return self.report_start(result);
            }
            Then::Run(launch) => {
                let result = self.launch(launch);
                if result.is_err() && self.debug.is_none() {
                    self.reply_error(Errno::NotPermitted)
                } else {
                    return self.report_start(result);
                }
            }
            Then::Restart(launch) => {
                if self.launch(launch).is_err() && self.debug.is_some() {
                    return Step::Detach(Then::Done(Ok(0)));
                }
                Ok(0)
            }
        })
    }
}

/// Reads the title ID, the media type and the flags. Each of them is text, which comes as
/// hexadecimal digits.
fn parse_launch(mut request: Request<'_>) -> Result<Launch, Errno> {
    /// Longest argument.
    const SIZE: usize = 16;

    let mut arguments = [[0; SIZE + 1]; 3];
    if request.is_empty() {
        return Err(Errno::Malformed);
    }
    for argument in &mut arguments {
        if request.is_empty() {
            break;
        }
        let (digits, rest) = request.split(|byte| byte == b';');
        if digits.len() < 2 || !digits.len().is_multiple_of(2) {
            return Err(Errno::Malformed);
        }
        let size = digits.len() / 2;
        let argument = argument[..SIZE].get_mut(..size).ok_or(Errno::Invalid)?;
        if request.decode_hex(argument) == 0 {
            return Err(Errno::Malformed);
        }
        request = rest.unwrap_or(request.skip(digits.len()));
    }

    let [title_id, media_type, flags] = arguments
        .each_ref()
        .map(|argument| Request::new(argument, SIZE));
    let number = |argument: Request<'_>, base, max| {
        let values = argument.list(0, 0, base, max);
        values.map(|([value], _)| value).ok_or(Errno::Invalid)
    };
    if title_id.is_empty() {
        return Err(Errno::Invalid);
    }
    Ok(Launch {
        title_id: number(title_id, Base::Hex, u64::MAX)?,
        media_type: if media_type.is_empty() {
            0
        } else {
            let value = number(media_type, Base::PrefixedHex, u32::MAX.into())?;
            u8::try_from(value).map_err(|_| Errno::Invalid)?
        },
        flags: if flags.is_empty() {
            LOAD_DEPENDENCIES
        } else {
            number(flags, Base::PrefixedHex, u32::MAX.into())? as u32
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn launch(text: &[u8]) -> Result<Launch, Errno> {
        parse_launch(Request::new(text, text.len()))
    }

    #[test]
    fn programs() {
        let expected = Launch {
            title_id: 0x0004_0000_0000_1234,
            media_type: 0,
            flags: LOAD_DEPENDENCIES,
        };
        let title_id = b"30303034303030303030303031323334";
        assert_eq!(launch(title_id), Ok(expected));
        let all = [&title_id[..], b";3078", b"31;3130"].concat();
        let expected = Launch {
            media_type: 1,
            flags: 0x10,
            ..expected
        };
        assert_eq!(launch(&all), Ok(expected));
    }

    #[test]
    fn wrong_programs() {
        assert_eq!(launch(b""), Err(Errno::Malformed));
        assert_eq!(launch(b";31"), Err(Errno::Malformed));
        assert_eq!(launch(b"313"), Err(Errno::Malformed));
        assert_eq!(launch(b"00"), Err(Errno::Invalid));
        assert_eq!(launch(b"7a"), Err(Errno::Invalid));
        assert_eq!(launch(b"31;313030"), Err(Errno::Invalid));
        assert_eq!(launch(&[b'3'; 34]), Err(Errno::Invalid));
    }
}
