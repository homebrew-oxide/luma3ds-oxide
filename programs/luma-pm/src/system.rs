// SPDX-License-Identifier: MIT
// Copyright (c) 2016-2020 TuxSH
//! The kernel and the services behind the process manager.

use core::cell::RefCell;
use core::ops::{Deref, DerefMut};
use core::ptr;

use ctru_services::cfgu::Cfg;
use ctru_services::exheader::{Arm11StorageInfo, Info};
use ctru_services::fs::{ArchiveId, Fs, Path, PathType, ProgramInfo};
use ctru_services::fsreg::FsReg;
use ctru_services::loader::Loader;
use ctru_services::srv::{PublishFlags, Srv};
use ctru_services::srvpm::SrvPm;
use ctru_sys::os::{SHAREDCFG_VADDR, kernel_config};
use ctru_sys::svc::{self, ResetType, ResourceLimit, StartupInfo};
use ctru_sys::sync::{Mutex, MutexGuard, ReentrantMutex, ReentrantMutexGuard};
use ctru_sys::{Horizon, RawHandle, ResultCode};
use luma_module::require;
use luma_module::tasks::TaskRunner;
use luma_pm_core::{Console, Manager, ProcessList, Result, System, Task};

/// Where `svcKernelSetState` maps the firmware launch parameters.
const PARAMETERS: usize = 0x1200_0000;
/// The configuration that Luma3DS shares with its loader, in the shared configuration page.
const LUMA_SHARED: u32 = SHAREDCFG_VADDR + 0x800;

static PROCESSES: ReentrantMutex<RefCell<ProcessList>> =
    ReentrantMutex::new(RefCell::new(ProcessList::new()));

/// Too large for the stacks. Six are enough for everything that happens at once.
static EXHEADERS: [Mutex<[u64; 0x80]>; 6] = [const { Mutex::new([0; 0x80]) }; 6];

pub struct Services {
    pub srv: Srv<Horizon>,
    pub srvpm: SrvPm<Horizon>,
    pub loader: Loader<Horizon>,
    pub fsreg: FsReg<Horizon>,
}

#[derive(Clone, Copy)]
pub struct Pm {
    pub services: &'static Services,
    pub tasks: &'static TaskRunner<Task>,
}

pub struct Exheader(MutexGuard<'static, [u64; 0x80]>);

impl Deref for Exheader {
    type Target = Info;

    fn deref(&self) -> &Info {
        bytemuck::cast_ref(&*self.0)
    }
}

impl DerefMut for Exheader {
    fn deref_mut(&mut self) -> &mut Info {
        bytemuck::cast_mut(&mut *self.0)
    }
}

// The calls to the services stay out of line. Each of them takes a command buffer and more from the
// stack, which would otherwise be part of the frames of their callers.
impl System for Pm {
    type Processes<'a> = ReentrantMutexGuard<'static, RefCell<ProcessList>>;
    type Exheader<'a> = Exheader;
    type Config = Cfg<Horizon>;

    fn processes(&self) -> Self::Processes<'_> {
        PROCESSES.lock()
    }

    fn exheader(&self) -> Exheader {
        let free = EXHEADERS.iter().find_map(Mutex::try_lock);
        let mut buffer = require(free.ok_or(()));
        buffer.fill(0);
        Exheader(buffer)
    }

    fn console(&self) -> Console {
        let config = kernel_config();
        Console {
            syscore_version: config.kernel_syscore_version,
            app_memory_type: config.app_memory_type,
            app_region_size: config.memory_region_sizes[0],
            system_region_size: config.memory_region_sizes[1],
            home_menu_title: config.ns_title_id,
        }
    }

    fn system_info(&self, kind: u32, parameter: i32) -> (ResultCode, i64) {
        svc::system_info_with_code(kind, parameter)
    }

    fn system_tick(&self) -> u64 {
        svc::system_tick()
    }

    fn open_process(&self, process_id: u32) -> Result<RawHandle> {
        svc::open_process(process_id).map(|handle| handle.into_raw())
    }

    fn process_id(&self, process: RawHandle) -> Result<u32> {
        svc::process_id(process)
    }

    fn set_process_resource_limits(&self, process: RawHandle, limit: RawHandle) -> Result {
        svc::set_process_resource_limits(process, limit)
    }

    fn set_process_affinity_mask(&self, process: RawHandle, mask: u8) -> Result {
        svc::set_process_affinity_mask(process, &[mask], 2)
    }

    fn set_process_ideal_processor(&self, process: RawHandle, processor: i32) -> Result {
        svc::set_process_ideal_processor(process, processor)
    }

    fn debug_process(&self, process_id: u32) -> Result<RawHandle> {
        svc::debug_active_process(process_id).map(|handle| handle.into_raw())
    }

    fn run_process(&self, process: RawHandle, priority: i32, stack_size: u32) -> Result {
        let info = StartupInfo {
            priority,
            stack_size,
            ..StartupInfo::default()
        };
        svc::run(process, &info)
    }

    fn terminate_process(&self, process: RawHandle) -> Result {
        svc::terminate_process(process)
    }

    fn close_handle(&self, handle: RawHandle) {
        // Nothing is left to do about a handle that does not close.
        let _ = svc::close_handle(handle);
    }

    fn create_event(&self) -> Result<RawHandle> {
        svc::create_event(ResetType::OneShot).map(|handle| handle.into_raw())
    }

    fn signal_event(&self, event: RawHandle) -> Result {
        svc::signal_event(event)
    }

    fn clear_event(&self, event: RawHandle) -> Result {
        svc::clear_event(event)
    }

    fn create_resource_limit(&self) -> Result<RawHandle> {
        svc::create_resource_limit().map(|handle| handle.into_raw())
    }

    fn set_resource_limits(
        &self,
        limit: RawHandle,
        names: &[ResourceLimit],
        values: &[i64],
    ) -> Result {
        svc::set_resource_limit_values(limit, names, values)
    }

    fn resource_limit_maximum(&self, limit: RawHandle, name: ResourceLimit) -> Result<i64> {
        let mut value = [0];
        svc::resource_limit_maximums(limit, &[name], &mut value)?;
        Ok(value[0])
    }

    fn kernel_set_state(&self, kind: u32, parameters: [u32; 3]) -> Result {
        // SAFETY: the core only changes the scheduler, maps the launch parameters at an address
        // that nothing else uses, and launches firmware after ending every process.
        unsafe { svc::kernel_set_state(kind, parameters) }
    }

    fn sleep(&self, _: &Manager, nanoseconds: i64) {
        svc::sleep_thread(nanoseconds);
    }

    fn wait_terminated(&self, _: &Manager, event: RawHandle, timeout: i64) -> ResultCode {
        svc::wait_synchronization(event, timeout)
    }

    fn run_task(&self, _: &Manager, task: Task) {
        self.tasks.run(task);
    }

    #[inline(never)]
    fn load_process(&self, program: u64) -> Result<RawHandle> {
        let process = self.services.loader.load_process(program)?;
        Ok(process.into_raw())
    }

    #[inline(never)]
    fn register_program(&self, program: &ProgramInfo, update: &ProgramInfo) -> Result<u64> {
        self.services.loader.register_program(program, update)
    }

    #[inline(never)]
    fn unregister_program(&self, program: u64) -> Result {
        self.services.loader.unregister_program(program)
    }

    #[inline(never)]
    fn program_info(&self, program: u64, exheader: &mut Info) -> Result {
        self.services.loader.program_info_into(program, exheader)
    }

    #[inline(never)]
    fn register_storage(
        &self,
        process_id: u32,
        program: u64,
        info: &ProgramInfo,
        storage: &Arm11StorageInfo,
    ) -> Result {
        let fsreg = &self.services.fsreg;
        fsreg.register(process_id, program, info, storage)
    }

    #[inline(never)]
    fn unregister_storage(&self, process_id: u32) -> Result {
        self.services.fsreg.unregister(process_id)
    }

    #[inline(never)]
    fn register_services(&self, process_id: u32, services: &[[u8; 8]]) -> Result {
        self.services.srvpm.register_process(process_id, services)
    }

    #[inline(never)]
    fn unregister_services(&self, process_id: u32) -> Result {
        self.services.srvpm.unregister_process(process_id)
    }

    #[inline(never)]
    fn notify_process(&self, notification: u32, process: RawHandle) -> Result {
        self.services
            .srvpm
            .publish_to_process(notification, process)
    }

    #[inline(never)]
    fn publish(&self, notification: u32) -> Result {
        self.services
            .srv
            .publish(notification, PublishFlags::empty())
    }

    #[inline(never)]
    fn mount_sd_card(&self) -> Result {
        let fs = Fs::open(&self.services.srv)?;
        let empty = Path::new(PathType::EMPTY, &[0]);
        // The firmware launch follows, so neither is closed.
        core::mem::forget(fs.open_archive(ArchiveId::SDMC, empty)?);
        core::mem::forget(fs);
        Ok(())
    }

    #[inline(never)]
    fn open_config(&self) -> Result<Cfg<Horizon>> {
        Cfg::open(&self.services.srv)
    }

    #[inline(never)]
    fn read_config(&self, config: &Cfg<Horizon>, block: u32, data: &mut [u8]) -> Result {
        config.config_info_blk8(block, data)
    }

    fn with_parameters<R>(&self, f: impl FnOnce(&mut [u8; 0x1000]) -> R) -> R {
        let page = ptr::with_exposed_provenance_mut::<[u8; 0x1000]>(PARAMETERS);
        // SAFETY: the kernel mapped the page at the start, and only the thread that answers
        // commands reaches it, without nesting.
        f(unsafe { &mut *page })
    }

    fn copy_from_client(&self, address: u32, to: &mut [u8]) {
        let from = ptr::with_exposed_provenance::<u8>(address as usize);
        // SAFETY: the kernel mapped at least this much of the client's buffer for the request,
        // apart from every other memory of this process.
        unsafe { ptr::copy_nonoverlapping(from, to.as_mut_ptr(), to.len()) };
    }

    fn copy_to_client(&self, address: u32, from: &[u8]) {
        let to = ptr::with_exposed_provenance_mut::<u8>(address as usize);
        // SAFETY: as above, and the descriptor made the buffer writable.
        unsafe { ptr::copy_nonoverlapping(from.as_ptr(), to, from.len()) };
    }

    fn select_homebrew_title(&self) {
        let current = ptr::with_exposed_provenance_mut::<u64>(LUMA_SHARED as usize);
        // SAFETY: Luma3DS maps the page writable into this process. The selected title follows
        // the current one.
        unsafe { current.write_volatile(current.add(1).read_volatile()) };
    }
}
