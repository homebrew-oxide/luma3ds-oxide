// SPDX-License-Identifier: MIT
//! A kernel, the services and clients that answer at random, and a record of what the process
//! manager does. It knows nothing of the code under test, so the original C code can run in it
//! too.

use std::cell::RefCell;
use std::fmt::Write;

/// Commands, notifications and process ends in one run.
pub const STEPS: usize = 300;

pub const TIMEOUT: u32 = 0x0940_1BFE;
const QUEUE_FULL: u32 = 0xD860_6408;

/// Titles that are launched and terminated. Few, so that they meet again.
const APPLICATIONS: [u64; 6] = [
    0x0004_0000_0002_0500,
    0x0004_0000_0003_3400,
    0x0004_0000_0005_6200,
    0x0004_0000_0007_0000,
    0x0004_0000_2008_0002,
    0x0004_0010_0002_1000,
];
const SYSTEM_MODULES: [u64; 8] = [
    0x0004_0130_0000_1502,
    0x0004_0130_0000_1602,
    0x0004_0130_0000_1702,
    0x0004_0130_2000_1802,
    0x0004_0130_0000_2202,
    0x0004_0130_2000_2402,
    0x0004_0130_0000_2602,
    0x0004_0030_0000_8F02,
];
const RARE: [u64; 4] = [
    0x0004_0030_0000_8A02,
    0x0004_0000_0002_0500 | 1 << 35,
    0xFFFF_0000_0000_1200,
    0x0004_0001_0000_1000,
];

#[derive(Clone, Copy)]
pub struct Console {
    pub syscore_version: u32,
    pub app_memory_type: u32,
    pub app_region_size: u32,
    pub system_region_size: u32,
    pub home_menu_title: u64,
}

pub enum Action {
    App([u32; 64]),
    Debug([u32; 64]),
    Restart,
    Watch,
    Nothing,
}

struct Process {
    handle: u32,
    exited: bool,
    /// Was asked to end and will do so at some point.
    willing: bool,
}

struct World {
    state: u64,
    trace: String,
    console: Console,
    kext: bool,
    stolen: u32,
    config: u32,
    redirection_disabled: i64,
    firmware_on_sd: i64,
    kips: u32,
    next_handle: u32,
    next_pid: u32,
    events: Vec<u32>,
    terminated_signaled: bool,
    processes: Vec<Process>,
    programs: Vec<(u64, u64)>,
    tick: u64,
    steps: usize,
    patience: usize,
    parameters: [u8; 0x1000],
    client: Vec<u8>,
}

pub struct Sim(RefCell<World>);

/// The start of the client's buffers in the address space of the module.
pub const CLIENT: u32 = 0x2000_0000;

fn mix(value: u64) -> u64 {
    let value = (value ^ value >> 30).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    let value = (value ^ value >> 27).wrapping_mul(0x94d0_49bb_1331_11eb);
    value ^ value >> 31
}

pub fn hash(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, &byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x100_0000_01b3)
    })
}

impl World {
    fn random(&mut self, below: u32) -> u32 {
        self.state ^= self.state << 13;
        self.state ^= self.state >> 7;
        self.state ^= self.state << 17;
        ((self.state >> 16) % u64::from(below)) as u32
    }

    fn rarely(&mut self, one_in: u32) -> bool {
        self.random(one_in) == 0
    }

    fn pick<T: Copy>(&mut self, from: &[T]) -> T {
        from[self.random(from.len() as u32) as usize]
    }

    fn log(&mut self, line: std::fmt::Arguments<'_>) {
        self.trace.write_fmt(line).unwrap();
        self.trace.push('\n');
    }

    /// The result of a call that fails now and then.
    fn result(&mut self, one_in: u32) -> u32 {
        if self.rarely(one_in) {
            let code = self.pick(&[0xD900_1810, 0xC880_4465, 0xD8E0_07F7]);
            self.log(format_args!("  fails {code:x}"));
            code
        } else {
            0
        }
    }

    fn handle(&mut self) -> u32 {
        self.next_handle += 1;
        self.next_handle
    }

    fn title(&mut self) -> u64 {
        if self.rarely(2000) {
            // Of the other firmware, which the original does not survive.
            0x0004_0130_0000_1503
        } else if self.rarely(25) {
            self.pick(&RARE)
        } else if self.rarely(2) {
            self.pick(&APPLICATIONS)
        } else {
            self.pick(&SYSTEM_MODULES)
        }
    }

    fn timeout(&mut self) -> u64 {
        match self.random(6) {
            0 => u64::MAX,
            1 => 0,
            2 => 1,
            3 => (-5_i64) as u64,
            _ => u64::from(self.random(4_000_000)) * 1000,
        }
    }

    fn flags(&mut self) -> u32 {
        let mut flags = 0;
        for (bit, one_in) in [
            (1, 2),
            (2, 2),
            (4, 3),
            (8, 6),
            (0x100, 4),
            (0x200, 4),
            (0x1_0000, 4),
            (0x100_0000, 8),
        ] {
            if self.rarely(one_in) {
                flags |= bit;
            }
        }
        flags | self.random(3) << 4
    }

    fn program(&mut self, words: &mut [u32]) {
        let title = self.title();
        words[0] = title as u32;
        words[1] = (title >> 32) as u32;
        words[2] = self.random(3);
        words[3] = 0;
        if self.rarely(10) {
            words[2] |= 0xAB00;
        }
    }

    fn app_request(&mut self) -> [u32; 64] {
        let mut words = [0; 64];
        for word in words.iter_mut().skip(1).take(12) {
            *word = 0x5A5A_0000;
        }
        // The two that end everything are rare.
        let command = match self.random(100) {
            0..=31 => 1,
            32..=39 => 3,
            40..=47 => 4,
            48..=55 => 5,
            56..=57 if self.rarely(8) => 6,
            56..=57 if self.rarely(8) => 2,
            56..=57 => 8,
            58..=61 => 7,
            62..=66 => 8,
            67..=70 => 9,
            71..=78 => 10,
            79..=83 => 11,
            84..=89 => 12,
            90..=96 => 13,
            _ => self.pick(&[0, 14, 0x100]),
        };
        let (mut normal, mut translate) = (0, 0);
        let put = |words: &mut [u32; 64], at: usize, value: u64| {
            words[at] = value as u32;
            words[at + 1] = (value >> 32) as u32;
        };
        match command {
            1 => {
                self.program(&mut words[1..5]);
                words[5] = self.flags();
                normal = 5;
            }
            2 => {
                words[1] = self.pick(&[2, 3, 0x0000_0102]);
                let size = self.random(0x1800);
                words[2] = size;
                words[3] = size << 4 | 0xA;
                words[4] = CLIENT + self.random(64);
                (normal, translate) = (2, 2);
            }
            3 => {
                let timeout = self.timeout();
                put(&mut words, 1, timeout);
                normal = 2;
            }
            4 => {
                let title = self.title();
                let timeout = self.timeout();
                put(&mut words, 1, title);
                put(&mut words, 3, timeout);
                normal = 4;
            }
            5 => {
                words[1] = self.random(self.next_pid + 2);
                let timeout = self.timeout();
                put(&mut words, 2, timeout);
                normal = 3;
            }
            6 => {
                let timeout = self.timeout();
                put(&mut words, 1, timeout);
                words[3] = 0x20;
                words[4] = if self.rarely(4) {
                    u32::MAX
                } else {
                    self.random(self.next_pid + 2)
                };
                (normal, translate) = (2, 2);
            }
            7 | 9 => {
                let size = if self.rarely(8) {
                    0
                } else {
                    self.random(0x1800)
                };
                words[1] = size;
                words[2] = size << 4 | if command == 7 { 0xC } else { 0xA };
                words[3] = CLIENT + self.random(64);
                (normal, translate) = (1, 2);
            }
            8 => {
                self.program(&mut words[1..5]);
                normal = 4;
            }
            10 | 11 => {
                words[1] = u32::from(self.rarely(10));
                words[2] = if self.rarely(8) { self.random(12) } else { 9 };
                words[3] = if command == 10 {
                    self.random(100)
                } else {
                    u32::from(self.rarely(10))
                };
                words[4] = u32::from(self.rarely(10));
                words[5] = 0;
                normal = 5;
            }
            12 => {
                let title = self.title();
                put(&mut words, 1, title);
                normal = 2;
            }
            13 => {
                self.program(&mut words[1..5]);
                self.program(&mut words[5..9]);
                words[9] = self.flags();
                normal = 9;
            }
            _ => {}
        }
        words[0] = command << 16 | normal << 6 | translate;
        if self.rarely(20) {
            match self.random(3) {
                0 => words[0] ^= 1 << self.random(16),
                1 => words[2] ^= 1,
                _ => words[3] ^= 1,
            }
        }
        words
    }

    fn debug_request(&mut self) -> [u32; 64] {
        let mut words = [0; 64];
        let command = match self.random(100) {
            0..=19 => 1,
            20..=34 => 2,
            35..=54 => 3,
            55..=69 => 0x100,
            70..=76 => 0x101,
            77..=96 => 0x102,
            _ => self.pick(&[0, 4, 0x103]),
        };
        match command {
            1 | 2 | 0x102 => {
                self.program(&mut words[1..5]);
                words[5] = self.flags();
            }
            0x101 => words[1] = self.random(3),
            _ => {}
        }
        words[0] = command << 16 | self.random(8) << 6;
        words
    }

    /// The extended header of a title, always the same for the same title.
    fn exheader(&self, title: u64, to: &mut [u8; 0x400]) {
        let mut seed = mix(title);
        let mut next = |below: u64| {
            seed = mix(seed.wrapping_add(0x9e37_79b9_7f4a_7c15));
            seed % below
        };
        let mut put = |at: usize, bytes: &[u8]| to[at..at + bytes.len()].copy_from_slice(bytes);

        put(0x0d, &[next(4) as u8]);
        put(0x1c, &(next(8) as u32 * 0x1000).to_le_bytes());
        // Dependencies on system modules, some of them twice.
        let count = next(8).saturating_sub(3);
        for i in 0..count as usize {
            let dependency = SYSTEM_MODULES[next(8) as usize];
            put(0x40 + i * 8, &dependency.to_le_bytes());
        }
        let local = 0x200;
        let title_id = if next(5) == 0 {
            title ^ 0x2000_0000
        } else {
            title
        };
        put(local, &title_id.to_le_bytes());
        let core_version: u32 = if next(20) == 0 { 3 } else { 2 };
        put(local + 8, &core_version.to_le_bytes());
        let n3ds_mode = next(4) as u8;
        let o3ds_mode = next(6) as u8;
        put(
            local + 0xc,
            &[
                next(4) as u8,
                n3ds_mode,
                next(16) as u8 | o3ds_mode << 4,
                next(64) as u8,
            ],
        );
        let cpu_time = if next(2) == 0 { 0 } else { next(0x200) as u16 };
        put(local + 0x10, &cpu_time.to_le_bytes());
        put(local + 0x30, &next(u64::MAX).to_le_bytes());
        put(local + 0x48, &(next(u64::MAX) as u32).to_le_bytes());
        let services = next(40).min(34);
        for i in 0..services as usize {
            put(local + 0x50 + i * 8, &(next(u64::MAX) | 1).to_le_bytes());
        }
        put(local + 0x16f, &[next(5) as u8]);
    }
}

impl Sim {
    pub fn new(seed: u64) -> Self {
        let mut world = World {
            state: mix(seed) | 1,
            trace: String::new(),
            console: Console {
                syscore_version: 2,
                app_memory_type: 0,
                app_region_size: 0,
                system_region_size: 0,
                home_menu_title: 0,
            },
            kext: true,
            stolen: 0,
            config: 0,
            redirection_disabled: 0,
            firmware_on_sd: 0,
            kips: 0,
            next_handle: 0x100,
            next_pid: 0,
            events: Vec::new(),
            terminated_signaled: false,
            processes: Vec::new(),
            programs: Vec::new(),
            tick: 0,
            steps: 0,
            patience: 0,
            parameters: [0; 0x1000],
            client: (0..0x2000_u32)
                .map(|i| (mix(i.into()) >> 8) as u8)
                .collect(),
        };
        let new_3ds = world.rarely(2);
        world.console = Console {
            syscore_version: if world.rarely(10) { 3 } else { 2 },
            app_memory_type: if !new_3ds {
                world.random(6)
            } else if world.rarely(3) {
                7 + world.random(2)
            } else {
                6
            },
            app_region_size: world.pick(&[0x400_0000, 0x600_0000, 0x7C0_0000]),
            system_region_size: world.pick(&[
                0x100_0000, 0x120_0000, 0x2C0_0000, 0x3C0_0000, 0x640_0000, 0x800_0000,
            ]),
            home_menu_title: if world.rarely(5) {
                0
            } else {
                0x0004_0030_0000_8F02
            },
        };
        world.kext = !world.rarely(10);
        world.stolen = world.random(4) * 0x10_0000;
        world.config = world.random(u32::MAX);
        world.redirection_disabled = i64::from(world.rarely(2));
        world.firmware_on_sd = i64::from(world.rarely(2));
        world.kips = 5 + world.random(2);
        world.next_pid = world.kips;
        Self(RefCell::new(world))
    }

    pub fn trace(&self) -> String {
        self.0.borrow().trace.clone()
    }

    pub fn record(&self, line: std::fmt::Arguments<'_>) {
        self.0.borrow_mut().log(line);
    }

    pub fn next_action(&self) -> Option<Action> {
        let mut world = self.0.borrow_mut();
        world.steps += 1;
        if world.steps > STEPS {
            return None;
        }
        world.patience = 0;
        Some(match world.random(100) {
            0..=54 => Action::App(world.app_request()),
            55..=79 => Action::Debug(world.debug_request()),
            80..=81 => Action::Restart,
            82..=93 => Action::Watch,
            _ => {
                // The processes of the kernel do not end by themselves.
                let kips = world.kips;
                let count = world.processes.len() as u32;
                if count > kips {
                    let index = (kips + world.random(count - kips)) as usize;
                    world.processes[index].exited = true;
                }
                Action::Nothing
            }
        })
    }

    pub fn console(&self) -> Console {
        self.0.borrow().console
    }

    pub fn system_info(&self, kind: u32, parameter: i32) -> (u32, i64) {
        let world = self.0.borrow();
        match (kind, parameter) {
            (0x2_0000, 0) => (u32::from(world.kext), 0),
            (0x1_0000, 3) => (0, world.config.into()),
            (0x1_0000, 4 | 5) => (0, 0),
            (0x1_0000, 0x181) => (0, world.redirection_disabled),
            (0x1_0000, 0x203) => (0, world.firmware_on_sd),
            (0x1_0000, 0x301) => (0, world.stolen.into()),
            (26, 0) => (0, world.kips.into()),
            _ => panic!("unknown system information {kind:x} {parameter:x}"),
        }
    }

    pub fn tick(&self) -> u64 {
        let mut world = self.0.borrow_mut();
        let passed = world.random(1_500_000_000);
        world.tick += u64::from(passed);
        let tick = world.tick;
        world.log(format_args!("tick {tick}"));
        world.tick
    }

    pub fn open_process(&self, pid: u32) -> (u32, u32) {
        let mut world = self.0.borrow_mut();
        let handle = world.handle();
        world.processes.push(Process {
            handle,
            exited: false,
            willing: false,
        });
        world.log(format_args!("open process {pid} = {handle}"));
        (0, handle)
    }

    pub fn process_id(&self, process: u32) -> (u32, u32) {
        let mut world = self.0.borrow_mut();
        world.log(format_args!("process id {process}"));
        let code = world.result(200);
        let pid = world.next_pid;
        world.next_pid += 1;
        (code, pid)
    }

    pub fn load_process(&self, program: u64) -> (u32, u32) {
        let mut world = self.0.borrow_mut();
        world.log(format_args!("load process {program:x}"));
        let code = world.result(40);
        if code != 0 {
            return (code, 0);
        }
        let handle = world.handle();
        world.processes.push(Process {
            handle,
            exited: false,
            willing: false,
        });
        (0, handle)
    }

    pub fn call(&self, one_in: u32, line: std::fmt::Arguments<'_>) -> u32 {
        let mut world = self.0.borrow_mut();
        world.log(line);
        world.result(one_in)
    }

    pub fn new_handle(&self, one_in: u32, line: std::fmt::Arguments<'_>) -> (u32, u32) {
        let mut world = self.0.borrow_mut();
        world.log(line);
        let code = world.result(one_in);
        let handle = if code == 0 { world.handle() } else { 0 };
        (code, handle)
    }

    /// The first event tells of new processes, the second that the notified ones are gone.
    pub fn create_event(&self) -> (u32, u32) {
        let mut world = self.0.borrow_mut();
        let handle = world.handle();
        world.events.push(handle);
        world.log(format_args!("create event = {handle}"));
        (0, handle)
    }

    pub fn signal_event(&self, event: u32) -> u32 {
        let mut world = self.0.borrow_mut();
        world.log(format_args!("signal {event}"));
        if world.events[1] == event {
            world.terminated_signaled = true;
        }
        0
    }

    pub fn clear_event(&self, event: u32) -> u32 {
        let mut world = self.0.borrow_mut();
        world.log(format_args!("clear {event}"));
        if world.events[1] == event {
            world.terminated_signaled = false;
        }
        0
    }

    pub fn terminate_process(&self, process: u32) -> u32 {
        let mut world = self.0.borrow_mut();
        world.log(format_args!("terminate {process}"));
        for found in world.processes.iter_mut().filter(|p| p.handle == process) {
            found.exited = true;
        }
        world.result(30)
    }

    pub fn notify_process(&self, notification: u32, process: u32) -> u32 {
        let mut world = self.0.borrow_mut();
        world.log(format_args!("notify {process} of {notification:x}"));
        if world.rarely(3000) {
            return QUEUE_FULL;
        }
        let code = world.result(8);
        if code == 0 && notification == 0x100 {
            let kips = world.kips as usize;
            let index = world.processes.iter().position(|p| p.handle == process);
            // The processes of the kernel seldom end before the console does.
            let willing = if index.is_some_and(|index| index < kips) {
                world.rarely(10)
            } else {
                !world.rarely(40)
            };
            if let Some(index) = index {
                world.processes[index].willing |= willing;
            }
        }
        code
    }

    pub fn publish(&self, notification: u32) -> u32 {
        let mut world = self.0.borrow_mut();
        world.log(format_args!("publish {notification:x}"));
        if world.rarely(3000) {
            QUEUE_FULL
        } else {
            world.result(20)
        }
    }

    pub fn register_program(&self, program: &[u8; 16], update: &[u8; 16]) -> (u32, u64) {
        let mut world = self.0.borrow_mut();
        world.log(format_args!("register program {program:x?} {update:x?}"));
        let code = world.result(10);
        if code != 0 {
            return (code, 0);
        }
        let title = u64::from_le_bytes(update[..8].try_into().unwrap());
        let handle = u64::from(world.handle()) << 32 | 7;
        world.programs.push((handle, title));
        (0, handle)
    }

    pub fn program_info(&self, program: u64, exheader: &mut [u8; 0x400]) -> u32 {
        let mut world = self.0.borrow_mut();
        world.log(format_args!("program info {program:x}"));
        let found = world.programs.iter().find(|p| p.0 == program);
        let Some(&(_, title)) = found else {
            return 0xD8E0_07F7;
        };
        let code = world.result(40);
        if code == 0 {
            world.exheader(title, exheader);
        }
        code
    }

    pub fn set_limits(&self, limit: u32, names: &[u32], values: &[i64]) -> u32 {
        let mut world = self.0.borrow_mut();
        world.log(format_args!("limit {limit} {names:?} {values:x?}"));
        world.result(3000)
    }

    pub fn limit_maximum(&self, limit: u32, name: u32) -> (u32, i64) {
        let mut world = self.0.borrow_mut();
        world.log(format_args!("maximum {limit} {name}"));
        let code = world.result(20);
        let value = i64::from(world.random(101));
        (code, if code == 0 { value } else { 0 })
    }

    pub fn read_config(&self, block: u32, data: &mut [u8]) -> u32 {
        let mut world = self.0.borrow_mut();
        world.log(format_args!("config block {block:x} of {}", data.len()));
        if world.rarely(2000) {
            return 0xD8A0_83FA;
        }
        for byte in data {
            *byte = world.random(256) as u8;
        }
        0
    }

    /// Says whether the event is signaled, the time is up, or the watching thread gets to run.
    pub fn poll_wait(&self, timeout: i64) -> Wait {
        let mut world = self.0.borrow_mut();
        if std::mem::take(&mut world.terminated_signaled) {
            return Wait::Signaled;
        }
        if timeout != -1 && world.rarely(4) {
            world.log(format_args!("time out"));
            return Wait::TimedOut;
        }
        world.patience += 1;
        if world.patience < 200 {
            Wait::Watch
        } else {
            Wait::Stuck
        }
    }

    /// Lets one of the watched processes end. Returns its index in `handles`.
    pub fn choose(&self, handles: &[u32]) -> i32 {
        let mut world = self.0.borrow_mut();
        world.log(format_args!("watch {handles:?}"));
        if world.rarely(60) {
            return -1;
        }
        let ready: Vec<usize> = (1..handles.len())
            .filter(|&i| {
                let found = world.processes.iter().find(|p| p.handle == handles[i]);
                found.is_some_and(|p| p.exited || p.willing)
            })
            .collect();
        if ready.is_empty() || world.rarely(5) {
            return 0;
        }
        let index = world.pick(&ready);
        let handle = handles[index];
        for found in world.processes.iter_mut().filter(|p| p.handle == handle) {
            found.exited = true;
        }
        index as i32
    }

    /// Returns whether the caller still sleeps for something that can happen.
    pub fn sleep(&self, nanoseconds: i64) -> bool {
        let mut world = self.0.borrow_mut();
        world.log(format_args!("sleep {nanoseconds}"));
        world.patience += 1;
        world.patience < 200
    }

    pub fn parameters<R>(&self, f: impl FnOnce(&mut [u8; 0x1000]) -> R) -> R {
        let mut parameters = self.0.borrow().parameters;
        let result = f(&mut parameters);
        self.0.borrow_mut().parameters = parameters;
        result
    }

    pub fn read_client(&self, address: u32, to: &mut [u8]) {
        let at = (address - CLIENT) as usize;
        to.copy_from_slice(&self.0.borrow().client[at..at + to.len()]);
    }

    pub fn write_client(&self, address: u32, from: &[u8]) {
        let at = (address - CLIENT) as usize;
        let mut world = self.0.borrow_mut();
        world.client[at..at + from.len()].copy_from_slice(from);
        let sum = hash(from);
        world.log(format_args!("client gets {} bytes {sum:x}", from.len()));
    }

    /// What the firmware would find after the launch.
    pub fn record_parameters(&self) {
        let sum = hash(&self.0.borrow().parameters);
        self.record(format_args!("parameters {sum:x}"));
    }
}

pub enum Wait {
    Signaled,
    TimedOut,
    Watch,
    /// Nothing that could end the wait will happen.
    Stuck,
}
