// SPDX-License-Identifier: MIT OR GPL-2.0-or-later
//! Random sessions with a server.

use std::fmt::Write;

use luma_gdb_core::{HandleDescription, Slot};

use super::program::PROGRAM;
use super::{Client, Console, Host};

const STEPS: usize = 150;

/// The server, or the original.
pub trait Target {
    fn select(&self, process: u32);
    /// The port of the process, 1 if a client debugs it, or 0.
    fn slot(&self, process: u32) -> u32;
    fn offer_next_application(&self) -> bool;
    fn attach_next_application(&self);
}

impl Target for Host {
    fn select(&self, process: u32) {
        self.server.select(&self.console, process);
    }

    fn slot(&self, process: u32) -> u32 {
        match self.server.slot(process) {
            None => 0,
            Some(Slot::Attached { .. }) => 1,
            Some(Slot::Reserved) => 2,
            Some(Slot::Waiting { port }) => port.into(),
        }
    }

    fn offer_next_application(&self) -> bool {
        self.server.offer_next_application(&self.console).is_ok()
    }

    fn attach_next_application(&self) {
        self.server.attach_next_application(&self.console);
    }
}

pub struct Random(u64);

impl Random {
    pub fn new(seed: u64) -> Self {
        Self(seed)
    }

    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let value = (self.0 ^ self.0 >> 30).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        let value = (value ^ value >> 27).wrapping_mul(0x94d0_49bb_1331_11eb);
        value ^ value >> 31
    }

    pub fn below(&mut self, end: u32) -> u32 {
        (self.next() % u64::from(end)) as u32
    }

    pub fn pick<T: Copy>(&mut self, values: &[T]) -> T {
        values[self.below(values.len() as u32) as usize]
    }

    fn chance(&mut self, percent: u32) -> bool {
        self.below(100) < percent
    }
}

/// A console with a bit of everything.
pub fn console() -> Console {
    let console = Console::new(&PROGRAM);
    let mut state = console.lock();
    for name in [&b"menu"[..], b"longname", b"a"] {
        let id = state.start_process(name);
        state.process(id).unwrap().run();
    }
    state
        .files
        .insert("/file".into(), b"some #data} with $everything*".repeat(50));
    state.files.insert("/empty".into(), Vec::new());

    let name = |text: &[u8]| {
        let mut name = [0; 8];
        name[..text.len()].copy_from_slice(text);
        name
    };
    let mut class = [0; 32];
    class[..6].copy_from_slice(b"KEvent");
    let object = HandleDescription {
        address: 0xfff0_1234,
        class,
        references: 1,
        service: [0; 12],
        process: None,
        owner: None,
    };
    let handles = &mut state.process(1).unwrap().handles;
    for handle in 0..70 {
        handles.insert(0x2000 + handle, object);
    }
    let with_owner = HandleDescription {
        owner: Some(name(b"menu")),
        references: 0,
        ..object
    };
    handles.insert(0x1235, with_owner);
    let process = HandleDescription {
        process: Some(name(b"longname")),
        references: 3,
        ..object
    };
    handles.insert(0x1236, process);
    let service = HandleDescription {
        service: *b"fs:USER\0\0\0\0\0",
        ..object
    };
    handles.insert(0x1234, service);
    drop(state);
    console
}

pub fn frame(content: &[u8]) -> Vec<u8> {
    let sum = content
        .iter()
        .fold(0_u8, |sum, byte| sum.wrapping_add(*byte));
    [b"$", content, format!("#{sum:02x}").as_bytes()].concat()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut text, byte| {
        write!(text, "{byte:02x}").unwrap();
        text
    })
}

/// Makes packets that the original survives.
fn packet(random: &mut Random) -> Vec<u8> {
    const CODE: u32 = 0x10_0000;
    const PLACES: [u32; 14] = [
        CODE,
        CODE + 0x8,
        CODE + 0xc,
        CODE + 0x1c,
        CODE + 0x48,
        CODE + 0x54,
        CODE + 0x58,
        CODE + 0x60,
        CODE + 0x7c,
        CODE + 0x80,
        CODE + 0x88,
        CODE + 0x90,
        CODE + 0x94,
        CODE + 0x9c,
    ];
    const MEMORY: [u32; 9] = [
        CODE,
        CODE + 0xac,
        CODE + 0xffc,
        0x10_4000,
        0x10_6ff0,
        0x20_0000,
        0x0fff_fff0,
        0xfff0_0000,
        0xfff0_1ff8,
    ];
    const THREADS: [&str; 14] = [
        "0", "-1", "20", "23", "26", "29", "p2.20", "p2.23", "p2.0", "p2.-1", "p-1.-1", "p3.20",
        "2", "p2",
    ];

    let place = random.pick(&PLACES);
    let address = random.pick(&MEMORY) + random.below(8);
    let small = random.below(40);
    let register = random.pick(&[0, 1, 5, 12, 13, 14, 15, 16, 25, 26, 41, 42, 43, 44]);
    let thread = random.pick(&THREADS);
    let kind = random.below(5);
    let size = random.pick(&[1, 2, 2, 4, 4, 4, 3, 5]);
    let command = |text: &str| format!("qRcmd,{}", hex(text.as_bytes()));
    let text = match random.below(76) {
        0..=3 => "c".into(),
        4 => format!("vCont;c:{thread}"),
        5 => format!("vCont;c:{thread};C05"),
        6 => format!("vCont;C05:{thread};c"),
        7 => "vCont;c".into(),
        8 => format!("C{small:02x}"),
        9 => format!("c{:08x}", place << 12),
        10 => "?".into(),
        11 => "g".into(),
        12 => format!("p{register:x}"),
        13..=16 => format!("Pf={:08x}", place.swap_bytes()),
        17 => format!("P{register:x}={:08x}", address.swap_bytes()),
        18 => format!("P{register:x}={:08x}{:08x}", small << 9, address),
        19 => format!("H{}{thread}", random.pick(&["g", "c", "x"])),
        20 => format!("Hg{thread}"),
        21 => format!("T{thread}"),
        22..=24 => format!("m{address:x},{small:x}"),
        25 => format!("m{address:x},{:x}", random.pick(&[0, 0x1ff, 0x200, 0x201])),
        26 => format!("M{address:x},4:{:08x}", random.next() as u32),
        27 => format!("M{address:x},{small:x}:{}", hex(&vec![7; small as usize])),
        28 => format!("M{address:x},{size:x}:0102"),
        29..=33 => format!("Z0,{place:x},{}", random.pick(&[4, 4, 4, 2, 3])),
        34..=35 => format!("z0,{place:x},4"),
        36 => format!("Z0,{place:x},4;cmds:1"),
        37 => format!("Z{kind},{address:x},{size}"),
        38 => format!("z{kind},{address:x},{size}"),
        39 => format!("Z{kind},{:x},4", 0x10_4000 + 4 * random.below(3)),
        40 => format!("z{kind},{:x},4", 0x10_4000 + 4 * random.below(3)),
        41 => random
            .pick(&[
                "qSupported",
                "qSupported:multiprocess+;swbreak+",
                "qSupported:swbreak+;xmlRegisters=i386",
                "qSupported:;",
            ])
            .into(),
        42 => random.pick(&["qfThreadInfo", "qsThreadInfo", "qC"]).into(),
        43 => "qAttached".into(),
        44 => format!("qThreadExtraInfo,{thread}"),
        45 => format!("qGetTLSAddr:{:x},{small:x},0", 0x20 + 3 * random.below(3)),
        46 => format!("qSearch:memory:{:x};1000;{}", 0x10_0000, "hello"),
        47 => format!("qSearch:memory:{address:x};{small:x};\u{7}"),
        48 => format!("QThreadEvents:{}", random.pick(&["0", "1", "1", "2"])),
        49 => format!(
            "QCatchSyscalls:{}",
            random.pick(&["0", "1", "1;a;3d", "1;32;", "2", "1;8"])
        ),
        50 => format!(
            "qXfer:features:read:target.xml:{:x},{:x}",
            random.below(0x800),
            random.pick(&[0x3fb, 0x10, 0x1000])
        ),
        51 => format!(
            "qXfer:osdata:read:{}:0,{:x}",
            random.pick(&["", "cfwversion", "memory", "processes", "nothing"]),
            random.pick(&[0x3fb, 0x1000, 0x20])
        ),
        52 => format!("qXfer:osdata:read:processes:{:x},3fb", random.below(0x100)),
        53 => random
            .pick(&["qXfer:nothing:read::0,1", "qXfer:osdata:write::0,1"])
            .into(),
        54 => command(&format!("convertvatopa 0x{address:x}")),
        55 => command(random.pick(&["syncrequestinfo", "syncrequestinfo ", "syncrequestinfo x"])),
        56 => command(&format!(
            "translatehandle {}",
            random.pick(&["0x1234", "0x1235 ", "0x1236", "8192", "1", "x", ""])
        )),
        57 => command(random.pick(&["listallhandles", "listallhandles 0x4b", "listallhandles 1"])),
        58 => command(random.pick(&["getmmuconfig", "getmemregions", "flushcaches", "wrong"])),
        59 => command("toggleextmemaccess"),
        60 => command(random.pick(&["catchsvc 0", "catchsvc 1", "catchsvc 1;3d", "catchsvc"])),
        61 => command("getthreadpriority"),
        62 => format!("vFile:setfs:{}", random.below(2)),
        63 => {
            let path = random.pick(&["/file", "/empty", "/new", "/missing/", "/\u{e4}", ""]);
            let flags = random.pick(&[0, 1, 2, 0x202, 0x601, 0xe02, 0x8, 3]);
            format!("vFile:open:{},{flags:x},1ff", hex(path.as_bytes()))
        }
        64 => format!(
            "vFile:pread:{:x},{:x},{:x}",
            random.below(6),
            random.pick(&[10, 0x100, 0x3f0, 0x1000]),
            random.below(1500)
        ),
        65 => format!("vFile:pwrite:{:x},{small:x},text }}\u{3}", random.below(6)),
        66 => format!("vFile:close:{:x}", random.below(6)),
        67 => format!(
            "vFile:{}:{}",
            random.pick(&["fstat", "unlink", "readlink", "other"]),
            hex(random.pick(&["/file", "/new", "/", "/nothing"]).as_bytes())
        ),
        68 => random
            .pick(&[
                "!",
                "vCont?",
                "vMustReplyEmpty",
                "x",
                "qNothing",
                "QNothing:1",
            ])
            .into(),
        69 => random
            .pick(&["F0", "F-1,2", "F-1,9,C", "F3", "F", "F1234567890"])
            .into(),
        70 => format!("vAttach;{:x}", random.below(6)),
        71 => match random.below(4) {
            0 => format!("vRun;{}", hex(b"4000000001000")),
            1 => format!("vRun;{};{}", hex(b"4000000001000"), hex(b"0x1")),
            2 => format!("vRun;{}", hex(b"1234")),
            _ => "vRun;;31".into(),
        },
        72 => format!("D;{:x}", random.pick(&[2, 2, 2, 3])),
        73 => random.pick(&["D", "k", "vKill;2", "vKill;5", "R"]).into(),
        74 => format!("G{}", hex(&[small as u8; 204])),
        _ => {
            let data: Vec<u8> = (0..small).map(|index| b'a' + index as u8 % 20).collect();
            let text = String::from_utf8(data).unwrap();
            format!("X{:x},{small:x}:{text}", 0x10_5000)
        }
    };
    text.into_bytes()
}

/// Everything that can be seen of a session with the server. Each entry is a step.
pub fn run(seed: u64, console: &Console, target: &impl Target) -> Vec<String> {
    let mut random = Random::new(seed);
    let mut trace = Vec::new();
    let mut client: Option<Client> = None;
    let mut has_application = false;
    let is_first_extended = random.chance(50);

    for step in 0..STEPS {
        let Some(open) = &client else {
            let mut line = String::from("connect");
            let is_extended = step == 0 && is_first_extended || random.chance(30);
            let port = if !has_application && random.chance(20) {
                has_application = true;
                write!(line, " {}", target.offer_next_application()).unwrap();
                console.change(|state| {
                    let id = state.start_process(b"next");
                    state.waiting_application = Some(id);
                });
                target.attach_next_application();
                4003
            } else {
                if !is_extended && target.slot(1) == 0 {
                    target.select(1);
                }
                match target.slot(1) {
                    slot @ 4000..=4002 => slot as u16,
                    _ => 4000 + random.below(3) as u16,
                }
            };
            let new = console.connect(port);
            console.settle();
            for start in [
                "!",
                "qSupported:multiprocess+",
                "vAttach;2",
                "QStartNoAckMode",
            ] {
                let is_sent = match start {
                    "!" | "vAttach;2" => is_extended,
                    "QStartNoAckMode" => random.chance(30),
                    _ => random.chance(70),
                };
                if is_sent {
                    new.send(&frame(start.as_bytes()));
                    console.settle();
                }
            }
            let output = String::from_utf8_lossy(&new.receive()).into_owned();
            write!(line, " {port} -> {output} {}", target.slot(1)).unwrap();
            trace.push(line);
            client = Some(new);
            continue;
        };

        let data = match random.below(40) {
            0 => {
                client = None;
                console.settle();
                trace.push(format!("leave {}", target.slot(1)));
                continue;
            }
            1 => vec![3],
            2 => {
                let mut data = frame(&packet(&mut random));
                *data.last_mut().unwrap() ^= 1;
                data
            }
            _ => frame(&packet(&mut random)),
        };
        open.send(&data);
        let output = open.receive();
        trace.push(format!(
            "{} -> {} {} {}",
            String::from_utf8_lossy(&data),
            String::from_utf8_lossy(&output),
            open.is_open(),
            target.slot(1)
        ));
        if !open.is_open() {
            client = None;
            console.settle();
        }
    }
    trace
}

/// A short form of a trace.
pub fn hash(trace: &[String]) -> u64 {
    trace
        .iter()
        .flat_map(|line| line.bytes())
        .fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x100_0000_01b3)
        })
}
