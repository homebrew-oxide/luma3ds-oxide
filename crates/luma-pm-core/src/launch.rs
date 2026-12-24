// SPDX-License-Identifier: MIT
// Copyright (c) 2016-2020 TuxSH
//! Starting processes, their dependencies and the processes that wait for a debugger.

use ctru_services::exheader;
use ctru_services::fs::ProgramInfo;
use ctru_services::pmapp::LaunchFlags;
use ctru_sys::{RawHandle, ResultCode};

use crate::info::{self, DependencyTree, REBOOTING, nand_title, without_n3ds_bits};
use crate::process::{self, Id, Process, Slot, Status};
use crate::{Manager, Result, System, Task, load, publish, require, reslimit, store};

pub(crate) const NORMAL_APPLICATION: u32 = LaunchFlags::NORMAL_APPLICATION.0;
const LOAD_DEPENDENCIES: u32 = LaunchFlags::LOAD_DEPENDENCIES.0;
const NOTIFY_TERMINATION: u32 = LaunchFlags::NOTIFY_TERMINATION.0;
pub(crate) const QUEUE_DEBUG: u32 = LaunchFlags::QUEUE_DEBUG_APPLICATION.0;
const VARIATION_MASK: u32 = LaunchFlags::TERMINATION_NOTIFICATION_MASK.0;
const O3DS_MEMORY: u32 = LaunchFlags::FORCE_USE_O3DS_APP_MEM.0;
const O3DS_MAX_MEMORY: u32 = LaunchFlags::FORCE_USE_O3DS_MAX_APP_MEM.0;
pub(crate) const USE_UPDATE_TITLE: u32 = LaunchFlags::USE_UPDATE_TITLE.0;
/// An addition of Luma3DS: the dependencies are recorded but not started.
pub(crate) const FAKE_DEPENDENCIES: u32 = 1 << 24;

const APPLICATION_RUNS: ResultCode = ResultCode(0xC8A0_5BF0_u32 as i32);
const QUEUE_TAKEN: ResultCode = ResultCode(0xD8A0_5805_u32 as i32);
const NOTHING_QUEUED: ResultCode = ResultCode(0xD8A0_5804_u32 as i32);
const NEEDS_BATCH_UPDATE: ResultCode = ResultCode(0xD8E0_5803_u32 as i32);
const NO_FLAGS: ResultCode = ResultCode(0xD8E0_5802_u32 as i32);
const WRONG_SYSCORE: ResultCode = ResultCode(0xC8A0_5800_u32 as i32);

/// Published when an application started.
const APPLICATION_STARTED: u32 = 0x10C;
/// Published by Luma3DS when an application that was not to be debugged started.
const APPLICATION_LAUNCHED: u32 = 0x1000;

/// What to launch and how.
#[derive(Clone, Copy, Debug)]
pub struct Title {
    pub program: ProgramInfo,
    /// The update to run in place of the program, when the flags ask for it.
    pub update: ProgramInfo,
    pub flags: u32,
}

impl Title {
    fn new(program: ProgramInfo, flags: u32) -> Self {
        Self {
            program,
            update: program,
            flags,
        }
    }
}

/// Takes over the processes that the kernel started and gives some of them their file system
/// rights.
#[doc(alias = "Manager_RegisterKips")]
pub(crate) fn register_builtins(system: &impl System, manager: &Manager) {
    let count = system.system_info(26, 0).1 as u32;
    {
        let processes = system.processes();
        for pid in 0..count {
            let id = processes.borrow_mut().add();
            let handle = require(system.open_process(pid));
            {
                let mut list = processes.borrow_mut();
                let process = list.get_mut(id);
                process.handle = handle;
                process.pid = pid;
                process.references = 1;
                // All of them share one.
                process.title_id = 0x0004_0001_0000_1000;
                process.flags = process::KIP;
            }
            // The sixth is Rosalina, which is not limited.
            if pid < 5 {
                require(system.set_process_resource_limits(handle, manager.reslimit(3)));
            }
        }
    }

    // Loader does this for itself, as it does not depend on this program.
    let give_all_access = |pid, title_id| {
        let storage = exheader::Arm11StorageInfo {
            fs_access_info: exheader::FsAccess::from_bits_retain(u32::MAX),
            ..bytemuck::Zeroable::zeroed()
        };
        let program = 0xFFFF_0000_0000_0000;
        require(system.register_storage(pid, program, &nand_title(title_id), &storage));
    };
    give_all_access(2, 0x0004_0130_0000_1202);
    if count > 5 {
        give_all_access(5, 0x0004_0130_0000_6902);
    }
}

/// Once ErrDisp runs inside Rosalina, the title of the system is not started again.
#[doc(alias = "isTitleLaunchPrevented")]
fn is_prevented(system: &impl System, title_id: u64) -> bool {
    system.system_info(26, 0).1 >= 6 && without_n3ds_bits(title_id) & !1 == 0x0004_0030_0000_8A02
}

/// Creates the process of a registered program and grants it what its extended header asks for.
#[doc(alias = "loadWithoutDependencies")]
fn load_alone(
    system: &impl System,
    manager: &Manager,
    mut debug: Option<&mut RawHandle>,
    process: &mut Option<Id>,
    program: u64,
    title: &Title,
    exheader: &exheader::Info,
) -> Result {
    let (info, flags) = (&title.program, title.flags);
    if let Some(debug) = debug.as_deref_mut() {
        *debug = RawHandle::NULL;
    }
    *process = None;
    if info.program_id & 1 << 35 != 0 {
        return Err(NEEDS_BATCH_UPDATE);
    }

    let handle = system.load_process(program)?;
    let pid = system.process_id(handle)?;
    let local = &exheader.aci.local_caps;

    let id = {
        let processes = system.processes();
        let mut list = processes.borrow_mut();
        let id = list.add();
        *list.get_mut(id) = Process {
            handle,
            pid,
            title_id: local.title_id,
            program,
            launch_flags: flags,
            flags: 0,
            notification_variation: ((flags & VARIATION_MASK) >> 4) as u8,
            status: Status::Running,
            references: 1,
            media_type: info.media_type,
        };
        id
    };
    let _ = system.signal_event(manager.new_process_event());
    *process = Some(id);

    let services = &local.service_access;
    let count = services
        .iter()
        .position(|name| *name == [0; 8])
        .unwrap_or(services.len());
    // Luma3DS opens every archive to every program.
    let storage = exheader::Arm11StorageInfo {
        fs_access_info: exheader::FsAccess::from_bits_retain(u32::MAX),
        ..local.storage_info
    };
    system.register_storage(pid, program, info, &storage)?;
    system.register_services(pid, &services[..count])?;

    let category = usize::from(local.reslimit_category.0);
    if category < 4 {
        system.set_process_resource_limits(handle, manager.reslimit(category))?;
    }
    let core = local.core_info.flag0;
    system.set_process_affinity_mask(handle, core.affinity_mask())?;
    system.set_process_ideal_processor(handle, core.ideal_processor().into())?;

    if flags & NORMAL_APPLICATION != 0 {
        reslimit::apply_cpu_time_descriptor(system, manager, local.title_id, local.reslimits[0]);
        system.processes().borrow_mut().get_mut(id).flags |= process::NORMAL_APPLICATION;
    }
    if let Some(debug) = debug {
        *debug = system.debug_process(pid)?;
    }
    Ok(())
}

/// Like [`load_alone`], then starts every dependency that does not run yet.
#[doc(alias = "loadWithDependencies")]
// Its lists stay off the stack of the launches that need none.
#[inline(never)]
fn load_with_dependencies(
    system: &impl System,
    manager: &Manager,
    mut debug: Option<&mut RawHandle>,
    process: &mut Option<Id>,
    program: u64,
    title: &Title,
    exheader: &exheader::Info,
) -> Result {
    let close_debug = |debug: &mut Option<&mut RawHandle>| {
        if let Some(debug) = debug.as_deref_mut() {
            system.close_handle(*debug);
            *debug = RawHandle::NULL;
        }
    };
    let terminate = |id: Id| {
        let handle = system.processes().borrow().get(id).handle;
        let _ = system.terminate_process(handle);
    };

    let loaded = load_alone(
        system,
        manager,
        debug.as_deref_mut(),
        process,
        program,
        title,
        exheader,
    );
    if let Err(code) = loaded {
        close_debug(&mut debug);
        if let Some(id) = *process {
            terminate(id);
        }
        return Err(code);
    }
    let parent = process.expect("a loaded program has a process");

    let mut dependency_exheader = system.exheader();
    let mut tree = DependencyTree::new();
    tree.merge(system, exheader);
    let mut count = tree.titles.titles().len();
    if count > 0 {
        system.processes().borrow_mut().get_mut(parent).flags |= process::DEPENDENCIES_LOADED;
    }
    if title.flags & FAKE_DEPENDENCIES != 0 {
        count = 0;
    }

    let mut result = Ok(());
    let mut i = 0;
    // Grows with the dependencies of the dependencies.
    while i < count {
        if tree.processes[i].is_none() {
            let dependency = Title::new(nand_title(tree.titles.titles()[i]), 0);
            let mut launched = None;
            result = launch_one(
                system,
                manager,
                None,
                &mut launched,
                &dependency,
                &mut dependency_exheader,
            );
            tree.processes[i] = launched.map(|id| id as Slot);
            match (result, launched) {
                (Ok(()), Some(id)) => {
                    {
                        let processes = system.processes();
                        let mut list = processes.borrow_mut();
                        let launched = list.get_mut(id);
                        launched.flags |= process::AUTOLOADED | process::DEPENDENCIES_LOADED;
                        launched.add_references(u32::from(tree.references[i]) - 1);
                    }
                    tree.references[i] = 0;
                    tree.merge(system, &dependency_exheader);
                    count = tree.titles.titles().len();
                }
                (Err(code), Some(id)) => {
                    close_debug(&mut debug);
                    terminate(id);
                    return Err(code);
                }
                // A title whose start is prevented has no process.
                (_, None) => {}
            }
        }
        i += 1;
    }
    result
}

/// Registers, loads and runs one program. The process stays in `process` if it was created, even
/// when a later step fails.
#[doc(alias = "launchTitleImpl")]
fn launch_one(
    system: &impl System,
    manager: &Manager,
    mut debug: Option<&mut RawHandle>,
    process: &mut Option<Id>,
    title: &Title,
    exheader: &mut exheader::Info,
) -> Result {
    let (info, mut flags) = (&title.program, title.flags);
    *process = None;
    if let Some(debug) = debug.as_deref_mut() {
        *debug = RawHandle::NULL;
    }
    if is_prevented(system, info.program_id) {
        return Ok(());
    }

    if flags & NORMAL_APPLICATION != 0 {
        flags |= LOAD_DEPENDENCIES;
    } else {
        flags &= !(USE_UPDATE_TITLE | O3DS_MEMORY | O3DS_MAX_MEMORY);
    }
    let update = if flags & USE_UPDATE_TITLE != 0 {
        &title.update
    } else {
        info
    };
    let program = info::register(system, info, update)?;

    let syscore = system.console().syscore_version;
    let read = match system.program_info(program, exheader) {
        Ok(()) if syscore == 2 && exheader.aci.local_caps.core_info.core_version != syscore => {
            Err(WRONG_SYSCORE)
        }
        other => other,
    };
    if let Err(code) = read {
        let _ = system.unregister_program(program);
        return Err(code);
    }

    let console = system.console();
    if console.app_memory_type == 6 && flags & NORMAL_APPLICATION != 0 {
        set_application_memory(system, manager, flags, exheader);
    }

    let title = Title { flags, ..*title };
    let mut result = if flags & LOAD_DEPENDENCIES != 0 {
        load_with_dependencies(system, manager, debug, process, program, &title, exheader)
    } else {
        load_alone(system, manager, debug, process, program, &title, exheader)
    };

    let processes = system.processes();
    if result.is_ok() {
        let id = process.expect("a loaded program has a process");
        if flags & QUEUE_DEBUG != 0 {
            let mut list = processes.borrow_mut();
            if list.queued_for_debugger.is_none() {
                list.queued_for_debugger = Some(id);
            } else {
                result = Err(QUEUE_TAKEN);
            }
        } else {
            let handle = processes.borrow().get(id).handle;
            result = run(system, handle, exheader);
            if result.is_ok() && flags & NORMAL_APPLICATION != 0 {
                processes.borrow_mut().running_application = Some(id);
                publish(system, APPLICATION_STARTED);
            }
        }
    }

    if let Some(id) = *process {
        if result.is_err() {
            let handle = processes.borrow().get(id).handle;
            let _ = system.terminate_process(handle);
        } else if flags & NOTIFY_TERMINATION != 0 {
            processes.borrow_mut().get_mut(id).flags |= process::NOTIFY_TERMINATION;
        }
    }
    result
}

fn run(system: &impl System, process: RawHandle, exheader: &exheader::Info) -> Result {
    system.run_process(
        process,
        exheader.aci.local_caps.core_info.priority.into(),
        exheader.sci.codeset_info.stack_size,
    )
}

/// The New 3DS in the mode for large applications gives a title of the Old 3DS the amount it
/// would have there.
fn set_application_memory(
    system: &impl System,
    manager: &Manager,
    flags: u32,
    exheader: &exheader::Info,
) {
    let core = exheader.aci.local_caps.core_info;
    let forced = flags & O3DS_MEMORY != 0;
    let size = if forced && flags & O3DS_MAX_MEMORY != 0 {
        96
    } else if forced || core.flag2.n3ds_system_mode() == exheader::SystemMode::O3DS_PROD.0 {
        match exheader::SystemMode(core.flag0.o3ds_system_mode()) {
            exheader::SystemMode::O3DS_PROD => 64,
            exheader::SystemMode::DEV1 => 96,
            exheader::SystemMode::DEV2 => 80,
            _ => 0,
        }
    } else {
        return;
    };
    let _ = reslimit::set_app_memory(system, manager, size << 20);
}

/// [`launch_one`] with its own buffer, for callers that are not loading anything yet.
#[doc(alias = "launchTitleImplWrapper")]
pub(crate) fn launch(
    system: &impl System,
    manager: &Manager,
    debug: Option<&mut RawHandle>,
    pid: Option<&mut u32>,
    title: &Title,
) -> Result {
    if title.flags & NORMAL_APPLICATION != 0 && application_runs(system) {
        return Err(APPLICATION_RUNS);
    }
    let mut exheader = system.exheader();
    let mut process = None;
    let result = launch_one(system, manager, debug, &mut process, title, &mut exheader);
    if let (Some(pid), Some(id)) = (pid, process) {
        *pid = system.processes().borrow().get(id).pid;
    }
    result
}

fn application_runs(system: &impl System) -> bool {
    system.processes().borrow().running_application.is_some()
}

#[doc(alias = "LaunchTitle")]
pub(crate) fn launch_title(
    system: &impl System,
    manager: &Manager,
    pid: &mut u32,
    info: &ProgramInfo,
    mut flags: u32,
    allow_async: bool,
) -> Result {
    let originally_debugged = flags & QUEUE_DEBUG != 0;
    flags &= !USE_UPDATE_TITLE;
    if load(&manager.debug_next_application) && flags & NORMAL_APPLICATION != 0 {
        flags |= QUEUE_DEBUG;
    }
    if load(&manager.preparing_for_reboot) {
        return Err(REBOOTING);
    }

    let title_high = (info.program_id >> 32) as u32;
    // SAFE_FIRM cannot start the system modules and applets of the normal mode, and the reverse.
    assert!(
        !(system.console().syscore_version == 2
            && matches!(title_high, 0x0004_0030 | 0x0004_0130)
            && info.program_id & 0xff != 2),
        "title for the other firmware"
    );

    let running = {
        let processes = system.processes();
        let list = processes.borrow();
        if list.running_application.is_some() && flags & NORMAL_APPLICATION != 0 {
            return Err(APPLICATION_RUNS);
        }
        list.find_by_title(info.program_id)
    };

    if let Some(id) = running {
        let processes = system.processes();
        let mut list = processes.borrow_mut();
        let found = list.get_mut(id);
        found.flags &= !process::AUTOLOADED;
        *pid = found.pid;
        Ok(())
    } else if !allow_async || flags & QUEUE_DEBUG != 0 || flags & NORMAL_APPLICATION == 0 {
        let title = Title::new(*info, flags);
        let result = launch(system, manager, None, Some(pid), &title);
        if result.is_ok() && flags & NORMAL_APPLICATION != 0 {
            application_launched(system, manager, originally_debugged);
        }
        result
    } else {
        *pid = u32::MAX;
        system.run_task(manager, Task::Launch(Title::new(*info, flags)));
        Ok(())
    }
}

fn application_launched(system: &impl System, manager: &Manager, originally_debugged: bool) {
    store(&manager.debug_next_application, false);
    if !originally_debugged {
        publish(system, APPLICATION_LAUNCHED);
    }
}

/// Starts the running application's update in its place.
#[doc(alias = "LaunchTitleUpdate")]
pub(crate) fn launch_update(
    system: &impl System,
    manager: &Manager,
    info: &ProgramInfo,
    update: &ProgramInfo,
    mut flags: u32,
) -> Result {
    {
        let processes = system.processes();
        if load(&manager.preparing_for_reboot) {
            return Err(REBOOTING);
        }
        if processes.borrow().running_application.is_some() {
            return Err(APPLICATION_RUNS);
        }
        if flags & !NORMAL_APPLICATION == 0 {
            return Err(NO_FLAGS);
        }
    }

    let originally_debugged = flags & QUEUE_DEBUG != 0;
    flags |= USE_UPDATE_TITLE;
    if load(&manager.debug_next_application) {
        flags |= QUEUE_DEBUG;
    }

    let title = Title {
        program: *info,
        update: *update,
        flags,
    };
    if flags & QUEUE_DEBUG != 0 {
        let result = launch(system, manager, None, None, &title);
        if result.is_ok() {
            application_launched(system, manager, originally_debugged);
        }
        result
    } else {
        system.run_task(manager, Task::Launch(title));
        Ok(())
    }
}

#[doc(alias = "LaunchApp")]
pub(crate) fn launch_application(
    system: &impl System,
    manager: &Manager,
    info: &ProgramInfo,
    flags: u32,
) -> Result {
    {
        let processes = system.processes();
        if processes.borrow().running_application.is_some() {
            return Err(APPLICATION_RUNS);
        }
        require(reslimit::set_app_cpu_time(system, manager, 0));
    }
    let flags = flags | LOAD_DEPENDENCIES | NORMAL_APPLICATION;
    launch_title(system, manager, &mut 0, info, flags, true)
}

/// Runs the process that waits for a debugger and hands out its debug handle.
#[doc(alias = "RunQueuedProcess")]
pub(crate) fn run_queued(system: &impl System, debug: &mut RawHandle) -> Result {
    let processes = system.processes();
    let (id, process) = {
        let mut list = processes.borrow_mut();
        let id = list.queued_for_debugger.ok_or(NOTHING_QUEUED)?;
        let process = *list.get(id);
        if process.has(process::NORMAL_APPLICATION) && list.running_application.is_some() {
            return Err(APPLICATION_RUNS);
        }
        list.queued_for_debugger = None;
        (id, process)
    };

    let mut exheader = system.exheader();
    let result = system
        .program_info(process.program, &mut exheader)
        .and_then(|()| {
            *debug = system.debug_process(process.pid)?;
            let handle = processes.borrow().get(id).handle;
            run(system, handle, &exheader)
        });
    match result {
        Ok(()) => {
            let normal = processes.borrow().get(id).has(process::NORMAL_APPLICATION);
            if normal {
                processes.borrow_mut().running_application = Some(id);
                publish(system, APPLICATION_STARTED);
            }
        }
        Err(_) => {
            let handle = {
                let mut list = processes.borrow_mut();
                let process = list.get_mut(id);
                process.flags &= !process::NOTIFY_TERMINATION;
                process.handle
            };
            let _ = system.terminate_process(handle);
        }
    }
    result
}

fn has_queued(system: &impl System) -> bool {
    system.processes().borrow().queued_for_debugger.is_some()
}

#[doc(alias = "LaunchAppDebug")]
pub(crate) fn launch_application_debug(
    system: &impl System,
    manager: &Manager,
    debug: &mut RawHandle,
    info: &ProgramInfo,
    flags: u32,
) -> Result {
    if has_queued(system) {
        return run_queued(system, debug);
    }
    let debug_next = {
        let processes = system.processes();
        if processes.borrow().running_application.is_some() {
            return Err(APPLICATION_RUNS);
        }
        let debug_next = load(&manager.debug_next_application);
        store(&manager.debug_next_application, false);
        require(reslimit::set_app_cpu_time(system, manager, 0));
        debug_next
    };

    let flags = flags & !USE_UPDATE_TITLE | NORMAL_APPLICATION;
    let title = Title::new(*info, flags);
    let result = launch(system, manager, Some(debug), None, &title);
    if result.is_err() {
        store(&manager.debug_next_application, debug_next);
    }
    result
}

/// An addition of Luma3DS: any title can be started under a debugger.
#[doc(alias = "LaunchTitleDebug")]
pub(crate) fn launch_title_debug(
    system: &impl System,
    manager: &Manager,
    debug: &mut RawHandle,
    info: &ProgramInfo,
    flags: u32,
) -> Result {
    if flags & NORMAL_APPLICATION != 0 {
        return launch_application_debug(system, manager, debug, info, flags);
    }
    if has_queued(system) {
        return run_queued(system, debug);
    }
    let title = Title::new(*info, flags & !USE_UPDATE_TITLE);
    launch(system, manager, Some(debug), None, &title)
}

/// Starts the HOME Menu that the kernel names.
#[doc(alias = "autolaunchSysmodules")]
pub fn autolaunch(system: &impl System, manager: &Manager) -> Result {
    let title_id = system.console().home_menu_title;
    if title_id == 0 {
        return Ok(());
    }
    let title = Title::new(nand_title(title_id), LOAD_DEPENDENCIES);
    launch(system, manager, None, None, &title)
}
