// SPDX-License-Identifier: MIT
// Copyright (c) 2016-2020 TuxSH
//! The start of the program and its three threads.

use ctru_services::fsreg::FsReg;
use ctru_services::kernel::Ports;
use ctru_services::loader::Loader;
use ctru_services::srv::Srv;
use ctru_services::srvpm::SrvPm;
use ctru_sys::sync::OnceLock;
use ctru_sys::thread::{Processor, Stack, StaticThread};
use ctru_sys::{Horizon, svc};
use luma_module::services::{Handler, Message, Service, serve};
use luma_module::tasks::TaskRunner;
use luma_module::{connect_srv, require, wait_for_port};
use luma_pm_core::{
    Manager, Task, Watch, app_command, autolaunch, chainload_homebrew, debug_command,
};

use crate::system::{Pm, Services};

const WATCH_STACK_SIZE: usize = 0x1000;
/// The calls of Rust to the services need more stack than those of the original, and a launch
/// with dependencies nests them deepest. The main thread gets the same in the RSF.
const TASK_STACK_SIZE: usize = 0x2000;
const PRIORITY: i32 = 0x17;
/// Sent to restart the running application, for the Homebrew Menu on SAFE_FIRM.
const RESTART_APPLICATION: u32 = 0x3000;

static SERVICES: OnceLock<Services> = OnceLock::new();
static MANAGER: Manager = Manager::new();
static TASKS: TaskRunner<Task> = TaskRunner::new();

fn system() -> Pm {
    Pm {
        services: require(SERVICES.get().ok_or(())),
        tasks: &TASKS,
    }
}

/// Before system version 7.0 `srv:pm` includes what `srv:` does.
fn connect() -> (Srv<Horizon>, SrvPm<Horizon>) {
    if Horizon.kernel_version() >> 16 & 0xff < 39 {
        let pm = wait_for_port(|| SrvPm::connect(&Horizon));
        (require(Srv::connect_with_pm(Horizon, &pm)), pm)
    } else {
        let srv = connect_srv();
        let pm = require(SrvPm::open(&srv));
        (srv, pm)
    }
}

fn watch_processes() {
    let system = system();
    loop {
        let watch = Watch::new(&system, &MANAGER);
        let (index, _) = svc::wait_synchronization_n(watch.handles(), false, -1);
        watch.signaled(&system, &MANAGER, index);
    }
}

fn run_tasks() {
    let system = system();
    TASKS.handle(|task| MANAGER.run_task(&system, task));
}

struct Commands(Pm);

impl Handler for Commands {
    fn request(&mut self, message: Message<'_>) {
        if message.service == 0 {
            app_command(&self.0, &MANAGER, message.words);
        } else {
            debug_command(&self.0, &MANAGER, message.words);
        }
    }

    fn notification(&mut self, _: u32) {
        // There is nobody to tell that no application runs.
        let _ = chainload_homebrew(&self.0, &MANAGER);
    }
}

/// Kept out of `main`, so that its frame is gone before the deep calls of the commands.
#[inline(never)]
fn start() -> Pm {
    let (srv, srvpm) = connect();
    let services = Services {
        loader: require(Loader::open(&srv)),
        fsreg: require(FsReg::open(&srv)),
        srvpm,
        srv,
    };
    require(SERVICES.set(services).map_err(drop));
    let system = system();
    MANAGER.init(&system);
    MANAGER.start(&system);
    system
}

pub fn main() {
    let system = start();

    static WATCH_STACK: Stack<WATCH_STACK_SIZE> = Stack::new();
    static TASK_STACK: Stack<TASK_STACK_SIZE> = Stack::new();
    static WATCHER: StaticThread = StaticThread::new(&WATCH_STACK);
    static WORKER: StaticThread = StaticThread::new(&TASK_STACK);
    require(WATCHER.start(PRIORITY, Processor::Default, watch_processes));
    require(WORKER.start(PRIORITY, Processor::Default, run_tasks));

    // The original goes on without the HOME Menu.
    let _ = autolaunch(&system, &MANAGER);

    const SERVED: &[Service] = &[
        Service {
            name: c"pm:app",
            max_sessions: 4,
            is_port: false,
        },
        Service {
            name: c"pm:dbg",
            max_sessions: 2,
            is_port: false,
        },
    ];
    require(serve(
        &system.services.srv,
        SERVED,
        &[RESTART_APPLICATION],
        &mut [],
        &mut Commands(system),
    ));
}
