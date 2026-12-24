// SPDX-License-Identifier: MIT
// Copyright (c) 2016-2020 TuxSH
//! The process manager: it starts and ends processes and divides the resources between them.
//!
//! Three threads share a [`Manager`] and reach the console through [`System`]: one answers
//! commands, one runs the slow ones as a [`Task`], and one watches the processes end.
#![no_std]
#![forbid(unsafe_code)]

mod firmlaunch;
mod info;
mod ipc;
mod launch;
mod monitor;
mod process;
mod reslimit;
mod termination;

use core::cell::RefCell;
use core::ops::{Deref, DerefMut};
use core::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering};

use ctru_services::exheader;
use ctru_services::fs::ProgramInfo;
use ctru_sys::svc::ResourceLimit;
use ctru_sys::{RawHandle, ResultCode};

pub use ipc::{app_command, debug_command};
pub use launch::{Title, autolaunch};
pub use monitor::Watch;
pub use process::ProcessList;
pub use termination::chainload_homebrew;

pub type Result<T = ()> = core::result::Result<T, ResultCode>;

/// What the kernel configuration page says about the console.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Console {
    pub syscore_version: u32,
    pub app_memory_type: u32,
    pub app_region_size: u32,
    pub system_region_size: u32,
    pub home_menu_title: u64,
}

impl Console {
    fn is_new_3ds(&self) -> bool {
        self.app_memory_type >= 6
    }
}

/// Work that the command thread hands to the task thread.
#[derive(Clone, Copy, Debug)]
pub enum Task {
    Launch(Title),
    Terminate {
        id: u64,
        timeout: i64,
        by_title: bool,
    },
    PrepareForReboot {
        caller: u32,
        timeout: i64,
    },
    LaunchFirmware {
        title_low: u32,
    },
    ChainloadHomebrew,
}

/// The kernel, the services and the threads as the process manager sees them.
pub trait System {
    /// The locked process list. The lock is recursive.
    type Processes<'a>: Deref<Target = RefCell<ProcessList>>
    where
        Self: 'a;
    /// One of the few buffers for extended headers.
    type Exheader<'a>: DerefMut<Target = exheader::Info>
    where
        Self: 'a;
    /// An open session with `cfg`.
    type Config;

    fn processes(&self) -> Self::Processes<'_>;
    /// A zeroed buffer. Panics when all are taken.
    fn exheader(&self) -> Self::Exheader<'_>;

    fn console(&self) -> Console;
    /// `svcGetSystemInfo` with its result code.
    fn system_info(&self, kind: u32, parameter: i32) -> (ResultCode, i64);
    fn system_tick(&self) -> u64;

    fn open_process(&self, process_id: u32) -> Result<RawHandle>;
    fn process_id(&self, process: RawHandle) -> Result<u32>;
    fn set_process_resource_limits(&self, process: RawHandle, limit: RawHandle) -> Result;
    fn set_process_affinity_mask(&self, process: RawHandle, mask: u8) -> Result;
    fn set_process_ideal_processor(&self, process: RawHandle, processor: i32) -> Result;
    fn debug_process(&self, process_id: u32) -> Result<RawHandle>;
    fn run_process(&self, process: RawHandle, priority: i32, stack_size: u32) -> Result;
    fn terminate_process(&self, process: RawHandle) -> Result;
    fn close_handle(&self, handle: RawHandle);
    fn create_event(&self) -> Result<RawHandle>;
    fn signal_event(&self, event: RawHandle) -> Result;
    fn clear_event(&self, event: RawHandle) -> Result;
    fn create_resource_limit(&self) -> Result<RawHandle>;
    fn set_resource_limits(
        &self,
        limit: RawHandle,
        names: &[ResourceLimit],
        values: &[i64],
    ) -> Result;
    fn resource_limit_maximum(&self, limit: RawHandle, name: ResourceLimit) -> Result<i64>;
    /// `svcKernelSetState`. The process manager only changes the scheduler, maps the firmware
    /// launch parameters and launches firmware.
    fn kernel_set_state(&self, kind: u32, parameters: [u32; 3]) -> Result;

    fn sleep(&self, manager: &Manager, nanoseconds: i64);
    /// Waits until the watching thread reports that the notified processes are gone.
    fn wait_terminated(&self, manager: &Manager, event: RawHandle, timeout: i64) -> ResultCode;
    /// Hands a task to the task thread once it is idle.
    fn run_task(&self, manager: &Manager, task: Task);

    fn load_process(&self, program: u64) -> Result<RawHandle>;
    fn register_program(&self, program: &ProgramInfo, update: &ProgramInfo) -> Result<u64>;
    fn unregister_program(&self, program: u64) -> Result;
    fn program_info(&self, program: u64, exheader: &mut exheader::Info) -> Result;
    fn register_storage(
        &self,
        process_id: u32,
        program: u64,
        info: &ProgramInfo,
        storage: &exheader::Arm11StorageInfo,
    ) -> Result;
    fn unregister_storage(&self, process_id: u32) -> Result;
    fn register_services(&self, process_id: u32, services: &[[u8; 8]]) -> Result;
    fn unregister_services(&self, process_id: u32) -> Result;
    fn notify_process(&self, notification: u32, process: RawHandle) -> Result;
    /// Publishes a notification to whoever subscribed to it.
    fn publish(&self, notification: u32) -> Result;
    /// Opens the SD card and leaves it open.
    fn mount_sd_card(&self) -> Result;
    fn open_config(&self) -> Result<Self::Config>;
    fn read_config(&self, config: &Self::Config, block: u32, data: &mut [u8]) -> Result;

    /// The page that the firmware launch parameters are mapped at.
    fn with_parameters<R>(&self, f: impl FnOnce(&mut [u8; 0x1000]) -> R) -> R;
    /// Reads from a buffer that a client mapped into this process.
    fn copy_from_client(&self, address: u32, to: &mut [u8]);
    fn copy_to_client(&self, address: u32, from: &[u8]);
    /// Makes the title that was selected for 3DSX programs the current one.
    fn select_homebrew_title(&self);
}

/// The state besides the process list.
#[derive(Debug)]
pub struct Manager {
    reslimits: [AtomicU32; 4],
    new_process_event: AtomicU32,
    terminated_event: AtomicU32,
    waiting_for_termination: AtomicBool,
    preparing_for_reboot: AtomicBool,
    debug_next_application: AtomicBool,
    default_app_memory: AtomicU32,
    max_app_cpu_time: AtomicU8,
    redirect_app_threads: AtomicBool,
}

const fn zero() -> AtomicU32 {
    AtomicU32::new(0)
}

impl Manager {
    pub const fn new() -> Self {
        Self {
            reslimits: [zero(), zero(), zero(), zero()],
            new_process_event: zero(),
            terminated_event: zero(),
            waiting_for_termination: AtomicBool::new(false),
            preparing_for_reboot: AtomicBool::new(false),
            debug_next_application: AtomicBool::new(false),
            default_app_memory: zero(),
            max_app_cpu_time: AtomicU8::new(0),
            redirect_app_threads: AtomicBool::new(false),
        }
    }

    /// Reads the settings of Luma3DS and creates the events. Comes before [`Self::start`].
    #[doc(alias("readLumaConfig", "Manager_Init"))]
    pub fn init(&self, system: &impl System) {
        // Only Luma3DS answers this one, and with a result code of 1.
        if system.system_info(0x2_0000, 0).0 == ResultCode(1) {
            let config = system.system_info(0x1_0000, 3).1 as u32;
            store(&self.redirect_app_threads, config & 1 << 3 != 0);
        }
        store_handle(&self.new_process_event, require(system.create_event()));
        store_handle(&self.terminated_event, require(system.create_event()));
    }

    /// Creates the resource limits, takes over the processes that the kernel started and maps the
    /// firmware launch parameters.
    pub fn start(&self, system: &impl System) {
        // The original goes on without the limits that could not be created.
        let _ = reslimit::create(system, self);
        launch::register_builtins(system, self);
        require(system.kernel_set_state(3, [0, 0x1200_0000, 0]));
    }

    /// Runs one task on the task thread.
    pub fn run_task(&self, system: &impl System, task: Task) {
        match task {
            Task::Launch(title) => {
                // Nobody is left to tell.
                let _ = launch::launch(system, self, None, None, &title);
            }
            Task::Terminate {
                id,
                timeout,
                by_title,
            } => termination::terminate_matching(system, self, id, timeout, by_title),
            Task::PrepareForReboot { caller, timeout } => {
                termination::reboot(system, self, caller, timeout);
            }
            Task::LaunchFirmware { title_low } => {
                firmlaunch::launch(system, self, title_low);
            }
            Task::ChainloadHomebrew => termination::chainload(system, self),
        }
    }

    fn reslimit(&self, category: usize) -> RawHandle {
        RawHandle(self.reslimits[category].load(Ordering::SeqCst))
    }

    fn new_process_event(&self) -> RawHandle {
        RawHandle(self.new_process_event.load(Ordering::SeqCst))
    }

    fn terminated_event(&self) -> RawHandle {
        RawHandle(self.terminated_event.load(Ordering::SeqCst))
    }
}

impl Default for Manager {
    fn default() -> Self {
        Self::new()
    }
}

fn load(flag: &AtomicBool) -> bool {
    flag.load(Ordering::SeqCst)
}

fn store(flag: &AtomicBool, value: bool) {
    flag.store(value, Ordering::SeqCst);
}

fn store_handle(slot: &AtomicU32, handle: RawHandle) {
    slot.store(handle.0, Ordering::SeqCst);
}

#[doc(alias = "assertSuccess")]
#[track_caller]
fn require<T>(result: Result<T>) -> T {
    match result {
        Ok(value) => value,
        Err(code) => panic!("{code:?}"),
    }
}

/// `svcPublishToSubscriber` and the like fail with this when a queue of notifications is full.
const QUEUE_FULL: ResultCode = ResultCode(0xD860_6408_u32 as i32);

#[doc(alias = "notifySubscribers")]
fn publish(system: &impl System, notification: u32) {
    assert!(system.publish(notification) != Err(QUEUE_FULL));
}
