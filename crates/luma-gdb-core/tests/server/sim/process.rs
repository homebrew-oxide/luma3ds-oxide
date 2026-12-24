// SPDX-License-Identifier: MIT OR GPL-2.0-or-later
//! Processes with threads, memory and the events that a debugger gets.

use std::collections::{BTreeMap, VecDeque};

use ctru_sys::svc::{
    AttachProcessEvent, AttachThreadEvent, BreakReason, DebugEvent, DebugEventInfo,
    DebuggerBreakExceptionEvent, ExceptionDetails, ExceptionEvent, ExceptionEventType,
    ExitProcessEvent, ExitProcessReason, ExitThreadEvent, ExitThreadReason, FaultExceptionEvent,
    OutputStringEvent, StopPointExceptionEvent, StopPointType, UserBreakExceptionEvent,
};
use luma_gdb_core::{HandleDescription, Registers};

use super::cpu::{self, Trap};

const PAGE: usize = 0x1000;
const PC: usize = 15;

/// How many instructions run before the process counts as busy.
const BUDGET: usize = 20_000;

/// How often a process stops for a debugger at most. A damaged program could go on like that for ever.
const STOPS: usize = 500;

/// Address of the thread local storage of the first thread.
const LOCAL_STORAGE: u32 = 0x1ff8_2000;

#[derive(Default)]
pub struct Memory(BTreeMap<u32, Box<[u8; PAGE]>>);

impl Memory {
    pub fn map(&mut self, address: u32, size: usize) {
        for page in 0..size.div_ceil(PAGE) as u32 {
            let page = address / PAGE as u32 + page;
            self.0.entry(page).or_insert_with(|| Box::new([0; PAGE]));
        }
    }

    /// Address and size of each range.
    pub fn ranges(&self) -> Vec<(u32, u32)> {
        let mut ranges: Vec<(u32, u32)> = Vec::new();
        for &page in self.0.keys() {
            let (address, size) = (page * PAGE as u32, PAGE as u32);
            match ranges.last_mut() {
                Some(last) if last.0 + last.1 == address => last.1 += size,
                _ => ranges.push((address, size)),
            }
        }
        ranges
    }

    fn byte(&mut self, address: u32) -> Option<&mut u8> {
        let page = self.0.get_mut(&(address / PAGE as u32))?;
        Some(&mut page[address as usize % PAGE])
    }

    /// Fails without a change if a part is not there.
    pub fn read(&mut self, address: u32, buffer: &mut [u8]) -> Option<()> {
        let addresses = (0..buffer.len()).map(|offset| address.wrapping_add(offset as u32));
        let copy = addresses.map(|address| self.byte(address).copied());
        let copy = copy.collect::<Option<Vec<u8>>>()?;
        buffer.copy_from_slice(&copy);
        Some(())
    }

    pub fn write(&mut self, address: u32, data: &[u8]) -> Option<()> {
        self.read(address, &mut vec![0; data.len()])?;
        for (offset, &byte) in (0..).zip(data) {
            *self.byte(address.wrapping_add(offset))? = byte;
        }
        Some(())
    }

    pub fn word(&mut self, address: u32) -> Option<u32> {
        let mut bytes = [0; 4];
        self.read(address, &mut bytes)?;
        Some(u32::from_le_bytes(bytes))
    }

    pub fn load<const N: usize>(&mut self, address: u32) -> Result<[u8; N], Trap> {
        let mut bytes = [0; N];
        self.read(address, &mut bytes)
            .ok_or(Trap::NoData(address))?;
        Ok(bytes)
    }

    pub fn store(&mut self, address: u32, data: &[u8]) -> Result<(), Trap> {
        self.write(address, data).ok_or(Trap::NoData(address))
    }
}

/// A range of bytes that stops the process when it is accessed.
#[derive(Clone, Copy, Debug)]
pub struct Watchpoint {
    pub address: u32,
    pub size: u32,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Activity {
    Ready,
    Asleep,
    Ended,
}

pub struct Thread {
    pub id: u32,
    pub local_storage: u32,
    pub registers: Registers,
    pub priority: u32,
    pub activity: Activity,
    /// The supervisor call that it is about to make.
    syscall: Option<u32>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Status {
    /// It has no thread yet.
    Starting,
    Running,
    /// The debugger has to continue it.
    Stopped,
    Ended,
}

pub struct Process {
    pub id: u32,
    pub name: [u8; 8],
    pub memory: Memory,
    pub threads: Vec<Thread>,
    /// Index of the thread that runs.
    current: usize,
    stops: usize,
    entry: u32,
    pub status: Status,
    pub is_debugged: bool,
    pub events: VecDeque<DebugEventInfo>,
    /// The debugger got an event that it has to answer.
    pub has_to_continue: bool,
    pub syscall_mask: Option<[u32; 8]>,
    pub watchpoints: [Option<Watchpoint>; 2],
    pub handles: BTreeMap<u32, HandleDescription>,
}

impl Process {
    /// A program that waits for the debugger.
    pub fn new(id: u32, name: &[u8], program: &[u32]) -> Self {
        const ADDRESS: u32 = 0x10_0000;

        let mut memory = Memory::default();
        memory.map(ADDRESS, 4 * program.len());
        memory.map(ADDRESS + 0x4000, 0x3000);
        memory.map(0x0fff_e000, 0x2000);
        memory.map(LOCAL_STORAGE, PAGE);
        let code: Vec<u8> = program.iter().flat_map(|word| word.to_le_bytes()).collect();
        memory.write(ADDRESS, &code).unwrap();
        let mut padded = [0; 8];
        padded[..name.len()].copy_from_slice(name);
        Self {
            id,
            name: padded,
            memory,
            threads: Vec::new(),
            current: 0,
            stops: 0,
            entry: ADDRESS,
            status: Status::Starting,
            is_debugged: false,
            events: VecDeque::new(),
            has_to_continue: false,
            syscall_mask: None,
            watchpoints: [None; 2],
            handles: BTreeMap::new(),
        }
    }

    pub fn thread(&mut self, id: u32) -> Option<&mut Thread> {
        self.threads.iter_mut().find(|thread| thread.id == id)
    }

    /// The thread that runs, unless all of them sleep.
    pub fn running(&self) -> Option<u32> {
        let thread = self.threads.get(self.current)?;
        (thread.activity == Activity::Ready).then_some(thread.id)
    }

    fn report(&mut self, thread_id: u32, flags: u32, event: DebugEvent) {
        self.events.push_back(DebugEventInfo {
            thread_id,
            flags,
            event,
        });
    }

    /// Reports something that the debugger has to answer.
    fn stop(&mut self, event: DebugEvent) {
        let thread = self.threads.get(self.current).map_or(0, |thread| thread.id);
        self.report(thread, 1, event);
        self.status = Status::Stopped;
        self.stops += usize::from(self.is_debugged);
    }

    fn stop_with(&mut self, kind: ExceptionEventType, address: u32, details: ExceptionDetails) {
        self.stop(DebugEvent::Exception(ExceptionEvent {
            kind,
            address,
            details,
        }));
    }

    /// Starts a debugger, which first gets to know everything that there is.
    pub fn attach(&mut self) {
        self.is_debugged = true;
        let event = AttachProcessEvent {
            program_id: 0x0004_0000_0000_1000,
            process_name: self.name,
            process_id: self.id,
            other_flags: 0,
        };
        self.report(0, 1, DebugEvent::AttachProcess(event));
        for index in 0..self.threads.len() {
            let thread = &self.threads[index];
            if thread.activity != Activity::Ended {
                let event = AttachThreadEvent {
                    creator_thread_id: 0,
                    thread_local_storage: thread.local_storage,
                    entry_point: self.entry,
                };
                self.report(self.threads[index].id, 1, DebugEvent::AttachThread(event));
            }
        }
        let event = ExceptionEvent {
            kind: ExceptionEventType::ATTACH_BREAK,
            address: 0,
            details: ExceptionDetails::AttachBreak,
        };
        self.report(0, 1, DebugEvent::Exception(event));
        if self.status != Status::Starting {
            self.status = Status::Stopped;
        }
    }

    pub fn detach(&mut self) {
        self.is_debugged = false;
        self.events.clear();
        self.has_to_continue = false;
        self.syscall_mask = None;
        if self.status == Status::Stopped {
            self.status = Status::Running;
        }
    }

    /// Stops the process for the debugger.
    pub fn interrupt(&mut self) {
        let mut thread_ids = [-1; 4];
        if let Some(thread) = self.running() {
            thread_ids[1] = thread as i32;
        }
        let event = DebuggerBreakExceptionEvent { thread_ids };
        let details = ExceptionDetails::DebuggerBreak(event);
        self.stop_with(ExceptionEventType::DEBUGGER_BREAK, 0, details);
    }

    pub fn end(&mut self, thread: ExitThreadReason, process: ExitProcessReason) {
        self.status = Status::Ended;
        if !self.is_debugged {
            return;
        }
        for index in 0..self.threads.len() {
            if self.threads[index].activity != Activity::Ended {
                self.threads[index].activity = Activity::Ended;
                let event = DebugEvent::ExitThread(ExitThreadEvent { reason: thread });
                self.report(self.threads[index].id, 1, event);
            }
        }
        let event = DebugEvent::ExitProcess(ExitProcessEvent { reason: process });
        self.report(0, 0, event);
    }

    pub fn add_thread(&mut self, creator: u32, entry: u32, argument: u32, stack: u32) {
        let index = self.threads.len() as u32;
        let id = 0x20 + 3 * index;
        let local_storage = LOCAL_STORAGE + 0x200 * index;
        self.threads.push(Thread {
            id,
            local_storage,
            registers: cpu::registers(entry, argument, stack),
            priority: 0x30 - index % 3,
            activity: Activity::Ready,
            syscall: None,
        });
        if self.is_debugged {
            let event = AttachThreadEvent {
                creator_thread_id: creator,
                thread_local_storage: local_storage,
                entry_point: entry,
            };
            self.report(id, 1, DebugEvent::AttachThread(event));
            self.status = Status::Stopped;
        }
    }

    /// Runs until there is something to report, or until it is clear that this takes longer.
    pub fn run(&mut self) {
        if self.status == Status::Starting {
            self.status = Status::Running;
            self.add_thread(0, self.entry, 0, 0x1000_0000);
        }
        for _ in 0..BUDGET {
            let is_done = self.stops >= STOPS || self.running().is_none();
            if self.status != Status::Running || is_done {
                return;
            }
            self.step();
        }
    }

    fn step(&mut self) {
        let thread = &mut self.threads[self.current];
        if let Some(number) = thread.syscall.take() {
            self.syscall(number);
            return;
        }
        let address = thread.registers[PC];
        let mut registers = thread.registers;
        let trap = cpu::step(&mut registers, &mut self.memory);
        if trap.is_ok()
            && let Some(address) = self.watched(address)
        {
            // This is only looked at after the access, like on the console.
            self.threads[self.current].registers = registers;
            let event = StopPointExceptionEvent {
                kind: StopPointType::WATCHPOINT,
                fault_information: address,
            };
            let details = ExceptionDetails::StopPoint(event);
            self.stop_with(ExceptionEventType::STOP_POINT, registers[PC], details);
            return;
        }
        let thread = &mut self.threads[self.current];
        let fault =
            |fault_information| ExceptionDetails::Fault(FaultExceptionEvent { fault_information });
        match trap {
            Ok(()) => thread.registers = registers,
            Err(Trap::Syscall(0xff)) => {
                let event = StopPointExceptionEvent {
                    kind: StopPointType::SVC_FF,
                    fault_information: 0,
                };
                let details = ExceptionDetails::StopPoint(event);
                self.stop_with(ExceptionEventType::STOP_POINT, address, details);
            }
            Err(Trap::Syscall(number)) => {
                thread.registers[PC] = address.wrapping_add(4);
                if self.is_caught(number) {
                    self.threads[self.current].syscall = Some(number);
                    self.stop(DebugEvent::OutputString(OutputStringEvent {
                        string_address: 0xffff_fffe,
                        string_size: number,
                    }));
                } else {
                    self.syscall(number);
                }
            }
            Err(Trap::Undefined) => {
                self.stop_with(ExceptionEventType::UNDEFINED_INSTRUCTION, address, fault(0));
            }
            Err(Trap::NoInstruction) => {
                self.stop_with(ExceptionEventType::PREFETCH_ABORT, address, fault(0));
            }
            Err(Trap::NoData(data)) => {
                self.stop_with(ExceptionEventType::DATA_ABORT, address, fault(data));
            }
        }
    }

    /// The address that the instruction accesses if there is a watchpoint for it. This only knows
    /// `ldr` and `str` with an immediate offset.
    fn watched(&mut self, address: u32) -> Option<u32> {
        let instruction = self.memory.word(address)?;
        if instruction & 0x0f00_0000 != 0x0500_0000 {
            return None;
        }
        let base = self.threads[self.current].registers[(instruction >> 16 & 0xf) as usize];
        let offset = instruction & 0xfff;
        let accessed = if instruction & 1 << 23 != 0 {
            base.wrapping_add(offset)
        } else {
            base.wrapping_sub(offset)
        };
        let mut watchpoints = self.watchpoints.iter().flatten();
        watchpoints
            .any(|watchpoint| accessed.wrapping_sub(watchpoint.address) < watchpoint.size)
            .then_some(accessed)
    }

    fn is_caught(&self, number: u32) -> bool {
        self.syscall_mask.is_some_and(|mask| {
            let word = mask.get(number as usize / 32).copied().unwrap_or(0);
            word >> (31 - number % 32) & 1 != 0
        })
    }

    fn sleep(&mut self) {
        let next = (1..=self.threads.len())
            .map(|offset| (self.current + offset) % self.threads.len())
            .find(|&index| self.threads[index].activity == Activity::Ready);
        self.current = next.unwrap_or(self.current);
    }

    /// Does what a supervisor call does.
    fn syscall(&mut self, number: u32) {
        let thread = &mut self.threads[self.current];
        let id = thread.id;
        let [a, b, c, d] = [0, 1, 2, 3].map(|index| thread.registers[index]);
        thread.registers[0] = 0;
        match number {
            0x03 => self.end(ExitThreadReason::EXIT_PROCESS, ExitProcessReason::EXIT),
            0x08 => self.add_thread(id, b, c, d),
            0x09 => {
                thread.activity = Activity::Ended;
                let event = ExitThreadEvent {
                    reason: ExitThreadReason::EXIT,
                };
                self.stop(DebugEvent::ExitThread(event));
                self.sleep();
            }
            0x0a => self.sleep(),
            0x24 => {
                thread.activity = Activity::Asleep;
                self.sleep();
            }
            0x32 => {}
            0x3c => {
                let details = ExceptionDetails::UserBreak(UserBreakExceptionEvent {
                    kind: BreakReason(a),
                    cro_info: b,
                    cro_info_size: c,
                });
                self.stop_with(ExceptionEventType::USER_BREAK, 0, details);
            }
            0x3d => {
                self.stop(DebugEvent::OutputString(OutputStringEvent {
                    string_address: a,
                    string_size: b,
                }));
            }
            _ => {
                let details = ExceptionDetails::Fault(FaultExceptionEvent {
                    fault_information: number,
                });
                self.stop_with(ExceptionEventType::UNDEFINED_SYSCALL, 0, details);
            }
        }
        if self.is_caught(number) && self.status == Status::Running {
            self.stop(DebugEvent::OutputString(OutputStringEvent {
                string_address: 0xffff_ffff,
                string_size: number,
            }));
        }
        if !self.is_debugged && self.status == Status::Stopped {
            self.events.clear();
            self.status = Status::Running;
        }
    }
}
