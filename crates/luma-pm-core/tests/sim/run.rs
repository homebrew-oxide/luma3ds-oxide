// SPDX-License-Identifier: MIT
//! The process manager in the simulated world.

use std::cell::{Cell, RefCell};
use std::ops::{Deref, DerefMut};

use ctru_services::exheader::{Arm11StorageInfo, Info};
use ctru_services::fs::ProgramInfo;
use ctru_sys::svc::ResourceLimit;
use ctru_sys::{RawHandle, ResultCode};
use luma_pm_core::{
    Console, Manager, ProcessList, Result, System, Task, Watch, app_command, autolaunch,
    chainload_homebrew, debug_command,
};

use super::sim::{Action, Sim, TIMEOUT, Wait};

struct Machine<'a> {
    sim: &'a Sim,
    processes: RefCell<ProcessList>,
    buffers: Cell<u32>,
}

struct Buffer<'a> {
    info: Box<Info>,
    taken: &'a Cell<u32>,
}

impl Deref for Buffer<'_> {
    type Target = Info;

    fn deref(&self) -> &Info {
        &self.info
    }
}

impl DerefMut for Buffer<'_> {
    fn deref_mut(&mut self) -> &mut Info {
        &mut self.info
    }
}

impl Drop for Buffer<'_> {
    fn drop(&mut self) {
        self.taken.set(self.taken.get() - 1);
    }
}

fn check(code: u32) -> Result {
    ResultCode(code as i32).ok().map(drop)
}

fn handle((code, handle): (u32, u32)) -> Result<RawHandle> {
    check(code).map(|()| RawHandle(handle))
}

impl Machine<'_> {
    fn watch(&self, manager: &Manager) {
        let watch = Watch::new(self, manager);
        let index = self.sim.choose(&numbers(watch.handles()));
        watch.signaled(self, manager, index);
        // The thread goes on until it waits again.
        let watch = Watch::new(self, manager);
        self.sim
            .record(format_args!("blocked {:?}", numbers(watch.handles())));
    }
}

fn numbers(handles: &[RawHandle]) -> Vec<u32> {
    handles.iter().map(|handle| handle.0).collect()
}

fn bytes(info: &ProgramInfo) -> &[u8; 16] {
    bytemuck::cast_ref(info)
}

impl System for Machine<'_> {
    type Processes<'b>
        = &'b RefCell<ProcessList>
    where
        Self: 'b;
    type Exheader<'b>
        = Buffer<'b>
    where
        Self: 'b;
    type Config = ();

    fn processes(&self) -> &RefCell<ProcessList> {
        &self.processes
    }

    fn exheader(&self) -> Buffer<'_> {
        assert!(self.buffers.get() < 6, "no buffer left");
        self.buffers.set(self.buffers.get() + 1);
        Buffer {
            info: Box::new(bytemuck::Zeroable::zeroed()),
            taken: &self.buffers,
        }
    }

    fn console(&self) -> Console {
        let console = self.sim.console();
        Console {
            syscore_version: console.syscore_version,
            app_memory_type: console.app_memory_type,
            app_region_size: console.app_region_size,
            system_region_size: console.system_region_size,
            home_menu_title: console.home_menu_title,
        }
    }

    fn system_info(&self, kind: u32, parameter: i32) -> (ResultCode, i64) {
        let (code, value) = self.sim.system_info(kind, parameter);
        (ResultCode(code as i32), value)
    }

    fn system_tick(&self) -> u64 {
        self.sim.tick()
    }

    fn open_process(&self, process_id: u32) -> Result<RawHandle> {
        handle(self.sim.open_process(process_id))
    }

    fn process_id(&self, process: RawHandle) -> Result<u32> {
        let (code, pid) = self.sim.process_id(process.0);
        check(code).map(|()| pid)
    }

    fn set_process_resource_limits(&self, process: RawHandle, limit: RawHandle) -> Result {
        let line = format_args!("limits of {} are {}", process.0, limit.0);
        check(self.sim.call(4000, line))
    }

    fn set_process_affinity_mask(&self, process: RawHandle, mask: u8) -> Result {
        let line = format_args!("affinity of {} is {mask}", process.0);
        check(self.sim.call(100, line))
    }

    fn set_process_ideal_processor(&self, process: RawHandle, processor: i32) -> Result {
        let line = format_args!("processor of {} is {processor}", process.0);
        check(self.sim.call(100, line))
    }

    fn debug_process(&self, process_id: u32) -> Result<RawHandle> {
        let line = format_args!("debug {process_id}");
        handle(self.sim.new_handle(20, line))
    }

    fn run_process(&self, process: RawHandle, priority: i32, stack_size: u32) -> Result {
        let line = format_args!("run {} at {priority} with {stack_size:x}", process.0);
        check(self.sim.call(30, line))
    }

    fn terminate_process(&self, process: RawHandle) -> Result {
        check(self.sim.terminate_process(process.0))
    }

    fn close_handle(&self, handle: RawHandle) {
        self.sim.record(format_args!("close {}", handle.0));
    }

    fn create_event(&self) -> Result<RawHandle> {
        handle(self.sim.create_event())
    }

    fn signal_event(&self, event: RawHandle) -> Result {
        check(self.sim.signal_event(event.0))
    }

    fn clear_event(&self, event: RawHandle) -> Result {
        check(self.sim.clear_event(event.0))
    }

    fn create_resource_limit(&self) -> Result<RawHandle> {
        let line = format_args!("create resource limit");
        handle(self.sim.new_handle(500, line))
    }

    fn set_resource_limits(
        &self,
        limit: RawHandle,
        names: &[ResourceLimit],
        values: &[i64],
    ) -> Result {
        let names: Vec<u32> = names.iter().map(|&name| name as u32).collect();
        check(self.sim.set_limits(limit.0, &names, values))
    }

    fn resource_limit_maximum(&self, limit: RawHandle, name: ResourceLimit) -> Result<i64> {
        let (code, value) = self.sim.limit_maximum(limit.0, name as u32);
        check(code).map(|()| value)
    }

    fn kernel_set_state(&self, kind: u32, parameters: [u32; 3]) -> Result {
        let line = format_args!("kernel state {kind} {parameters:x?}");
        check(self.sim.call(3000, line))
    }

    fn sleep(&self, manager: &Manager, nanoseconds: i64) {
        assert!(self.sim.sleep(nanoseconds), "stuck");
        self.watch(manager);
    }

    fn wait_terminated(&self, manager: &Manager, event: RawHandle, timeout: i64) -> ResultCode {
        self.sim
            .record(format_args!("wait {} for {timeout}", event.0));
        loop {
            match self.sim.poll_wait(timeout) {
                Wait::Signaled => return ResultCode(0),
                Wait::TimedOut => return ResultCode(TIMEOUT as i32),
                Wait::Watch => self.watch(manager),
                Wait::Stuck => panic!("stuck"),
            }
        }
    }

    fn run_task(&self, manager: &Manager, task: Task) {
        self.sim.record(format_args!("task"));
        manager.run_task(self, task);
    }

    fn load_process(&self, program: u64) -> Result<RawHandle> {
        handle(self.sim.load_process(program))
    }

    fn register_program(&self, program: &ProgramInfo, update: &ProgramInfo) -> Result<u64> {
        let (code, program) = self.sim.register_program(bytes(program), bytes(update));
        check(code).map(|()| program)
    }

    fn unregister_program(&self, program: u64) -> Result {
        let line = format_args!("unregister program {program:x}");
        check(self.sim.call(20, line))
    }

    fn program_info(&self, program: u64, exheader: &mut Info) -> Result {
        check(
            self.sim
                .program_info(program, bytemuck::cast_mut::<Info, [u8; 0x400]>(exheader)),
        )
    }

    fn register_storage(
        &self,
        process_id: u32,
        program: u64,
        info: &ProgramInfo,
        storage: &Arm11StorageInfo,
    ) -> Result {
        let storage: &[u8; 0x20] = bytemuck::cast_ref(storage);
        let line = format_args!(
            "storage of {process_id} {program:x} {:x?} {storage:x?}",
            bytes(info)
        );
        check(self.sim.call(100, line))
    }

    fn unregister_storage(&self, process_id: u32) -> Result {
        let line = format_args!("unregister storage {process_id}");
        check(self.sim.call(20, line))
    }

    fn register_services(&self, process_id: u32, services: &[[u8; 8]]) -> Result {
        let line = format_args!("services of {process_id} {services:x?}");
        check(self.sim.call(100, line))
    }

    fn unregister_services(&self, process_id: u32) -> Result {
        let line = format_args!("unregister services {process_id}");
        check(self.sim.call(20, line))
    }

    fn notify_process(&self, notification: u32, process: RawHandle) -> Result {
        check(self.sim.notify_process(notification, process.0))
    }

    fn publish(&self, notification: u32) -> Result {
        check(self.sim.publish(notification))
    }

    fn mount_sd_card(&self) -> Result {
        check(self.sim.call(100, format_args!("mount the SD card")))
    }

    fn open_config(&self) -> Result {
        check(self.sim.call(2000, format_args!("open config")))
    }

    fn read_config(&self, (): &(), block: u32, data: &mut [u8]) -> Result {
        check(self.sim.read_config(block, data))
    }

    fn with_parameters<R>(&self, f: impl FnOnce(&mut [u8; 0x1000]) -> R) -> R {
        self.sim.parameters(f)
    }

    fn copy_from_client(&self, address: u32, to: &mut [u8]) {
        self.sim.read_client(address, to);
    }

    fn copy_to_client(&self, address: u32, from: &[u8]) {
        self.sim.write_client(address, from);
    }

    fn select_homebrew_title(&self) {
        self.sim.record(format_args!("select the Homebrew title"));
    }
}

/// Starts the process manager and lets the world act on it.
pub fn run(sim: &Sim) {
    let machine = Machine {
        sim,
        processes: RefCell::new(ProcessList::new()),
        buffers: Cell::new(0),
    };
    let manager = Manager::new();
    manager.init(&machine);
    manager.start(&machine);
    let started = autolaunch(&machine, &manager);
    let code = started.err().map_or(0, |code| code.0);
    sim.record(format_args!("started {code:x}"));

    while let Some(action) = sim.next_action() {
        match action {
            Action::App(mut words) => {
                app_command(&machine, &manager, &mut words);
                sim.record(format_args!("app reply {words:x?}"));
                sim.record_parameters();
            }
            Action::Debug(mut words) => {
                debug_command(&machine, &manager, &mut words);
                sim.record(format_args!("debug reply {words:x?}"));
            }
            Action::Restart => {
                let _ = chainload_homebrew(&machine, &manager);
            }
            Action::Watch => machine.watch(&manager),
            Action::Nothing => {}
        }
    }
}
