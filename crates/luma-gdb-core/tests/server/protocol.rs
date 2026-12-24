// SPDX-License-Identifier: MIT OR GPL-2.0-or-later
//! Talks to the server like a debugger does.

use luma_gdb_core::{NextApplicationError, Slot};

use crate::sim::process::Status;
use crate::sim::session::{self, Random, frame};
use crate::sim::{Client, Console, Host};

const LOOP: u32 = 0x10_000c;
const EXIT: u32 = 0x10_0098;
const DATA: u32 = 0x10_4000;

/// The content of all packets in what the server sent.
fn packets(bytes: &[u8]) -> Vec<String> {
    let text = String::from_utf8_lossy(bytes);
    let packets = text.trim_start_matches('+').split_terminator('$').skip(1);
    packets
        .map(|packet| {
            let (content, _) = packet.split_once('#').unwrap();
            assert_eq!(frame(content.as_bytes()), format!("${packet}").as_bytes());
            content.to_owned()
        })
        .collect()
}

fn ask_all(client: &Client, content: &str) -> Vec<String> {
    client.send(&frame(content.as_bytes()));
    packets(&client.receive())
}

/// Sends a packet that has one answer.
fn ask(client: &Client, content: &str) -> String {
    let mut answers = ask_all(client, content);
    assert_eq!(answers.len(), 1, "{content} -> {answers:?}");
    answers.remove(0)
}

fn monitor(client: &Client, command: &str) -> String {
    let digits: String = command.bytes().map(|byte| format!("{byte:02x}")).collect();
    let answer = ask(client, &format!("qRcmd,{digits}"));
    let bytes = (0..answer.len()).step_by(2);
    let bytes = bytes.map(|index| u8::from_str_radix(&answer[index..index + 2], 16).unwrap());
    String::from_utf8(bytes.collect()).unwrap()
}

/// Reads a register, as a number.
fn register(client: &Client, number: u32) -> u32 {
    u32::from_str_radix(&ask(client, &format!("p{number:x}")), 16)
        .unwrap()
        .swap_bytes()
}

fn start() -> (Console, Host) {
    let console = session::console();
    let host = Host::start(&console);
    (console, host)
}

#[test]
fn the_network_may_need_a_moment() {
    let console = session::console();
    console.lock().refused_sockets = 14;
    let host = Host::start(&console);
    let client = console.connect(4000);
    console.settle();
    assert_eq!(ask(&client, "!"), "OK");
    drop(client);
    host.stop();
}

/// A client that debugs the first process.
fn attached(console: &Console, host: &Host) -> Client {
    host.server.select(console, 1);
    let client = console.connect(4000);
    assert_eq!(client.receive(), b"");
    client
}

/// Debuggers begin with this. Before it, there is no current thread.
fn stopped(console: &Console, host: &Host) -> Client {
    let client = attached(console, host);
    assert_eq!(ask(&client, &format!("Pf={LOOP:08x}")), "E01");
    assert!(ask(&client, "?").starts_with("T00thread:"));
    client
}

fn is_debugged(console: &Console, process: u32) -> bool {
    console.lock().process(process).unwrap().is_debugged
}

#[test]
fn breakpoints_and_memory() {
    let (console, host) = start();
    let client = stopped(&console, &host);
    assert!(ask(&client, "qSupported:multiprocess+").starts_with("PacketSize=400;"));
    assert_eq!(ask(&client, "qAttached"), "1");

    assert_eq!(ask(&client, &format!("m{LOOP:x},4")), "004085e5");
    assert_eq!(ask(&client, &format!("Z0,{LOOP:x},4")), "OK");
    let stop = ask(&client, "c");
    assert!(
        stop.starts_with("T05thread:p2.") && stop.ends_with(";swbreak:;"),
        "{stop}"
    );
    assert_eq!(register(&client, 15), LOOP);
    // It is up to the client to take the breakpoint away before the process goes on.
    assert_eq!(ask(&client, "c"), stop);

    assert_eq!(ask(&client, "P4=00000005"), "OK");
    assert_eq!(register(&client, 4), 0x0500_0000);
    assert_eq!(ask(&client, "P4=02000000"), "OK");
    assert_eq!(ask(&client, &format!("M{DATA:x},2:abcd")), "OK");
    assert_eq!(ask(&client, &format!("m{DATA:x},4")), "abcd0000");
    assert_eq!(ask(&client, "m0,4"), "E0e");

    assert_eq!(ask(&client, &format!("z0,{LOOP:x},4")), "OK");
    assert_eq!(ask(&client, "D;2"), "OK");
    assert!(!client.is_open());
    assert!(!is_debugged(&console, 1));
    host.stop();
}

#[test]
fn watchpoints() {
    let (console, host) = start();
    let client = attached(&console, &host);
    assert_eq!(ask(&client, &format!("Z2,{DATA:x},4")), "OK");
    assert_eq!(ask(&client, &format!("Z3,{:x},4", DATA + 4)), "OK");
    assert_eq!(ask(&client, &format!("Z4,{:x},4", DATA + 8)), "E10");
    let stop = ask(&client, "c");
    assert!(stop.ends_with(&format!(";watch:{DATA:08x};")), "{stop}");

    // The process may not leave any behind for the next one.
    drop(client);
    console.settle();
    assert!(
        console
            .lock()
            .process(1)
            .unwrap()
            .watchpoints
            .iter()
            .all(Option::is_none)
    );
    let client = attached(&console, &host);
    for address in [DATA, DATA + 4] {
        assert_eq!(ask(&client, &format!("Z2,{address:x},4")), "OK");
    }
    drop(client);
    host.stop();
}

#[test]
fn requests_of_the_program() {
    let (console, host) = start();
    let client = attached(&console, &host);
    assert_eq!(
        ask_all(&client, "c"),
        ["O68656c6c6f0a", "Fopen,1000ac/5,601,1a4"]
    );
    // The process waits for the result, and the client can look at it.
    assert_eq!(ask(&client, "m1000ac,5"), "68656c6c6f");
    // The result replaces the list of parameters in the memory of the program, which does not write
    // that again.
    assert_eq!(ask_all(&client, "F7"), ["O68656c6c6f0a", "Fopen"]);
    // This should tell that the user stopped the process, but the original does not read it either.
    assert_eq!(ask(&client, "F-1,4,C"), "E8a");
    drop(client);
    host.stop();
}

#[test]
fn stops_when_the_client_wants_that() {
    let (console, host) = start();
    let client = stopped(&console, &host);
    let busy = 0x10_0094_u32.swap_bytes();
    assert_eq!(ask(&client, &format!("Pf={busy:08x}")), "OK");
    assert!(ask_all(&client, "c").is_empty());
    client.send(&[3]);
    assert!(packets(&client.receive())[0].starts_with("T02thread:"));
    client.send(&[3]);
    assert_eq!(packets(&client.receive()), ["S02"]);
    drop(client);
    host.stop();
}

#[test]
fn the_end_of_a_process() {
    let (console, host) = start();
    let client = stopped(&console, &host);
    assert_eq!(ask(&client, &format!("Pf={:08x}", EXIT.swap_bytes())), "OK");
    assert_eq!(ask(&client, "c"), "W00");
    assert_eq!(ask(&client, "?"), "W00");
    drop(client);
    console.settle();
    assert_eq!(host.server.slot(1), None);

    // With the extended protocol the client stays.
    let client = console.connect(4001);
    assert_eq!(ask(&client, "!"), "OK");
    assert!(ask(&client, "vAttach;3").starts_with("T00thread:"));
    assert_eq!(ask(&client, &format!("Pf={:08x}", EXIT.swap_bytes())), "OK");
    assert_eq!(ask(&client, "c"), "W00");
    assert!(client.is_open());
    assert!(ask(&client, "vAttach;4").starts_with("T00thread:"));
    assert_eq!(ask(&client, "vKill;4"), "OK");
    assert_eq!(ask(&client, "?"), "X0f");
    assert_eq!(console.lock().process(3).unwrap().status, Status::Ended);
    drop(client);
    host.stop();
}

#[test]
fn starts_programs() {
    let (console, host) = start();
    let client = console.connect(4002);
    // "4000000001000", which is a title ID.
    let run = "vRun;34303030303030303031303030";
    assert_eq!(ask(&client, run), "E01");
    assert_eq!(ask(&client, "!"), "OK");
    let stop = ask(&client, run);
    assert!(stop.starts_with("T02thread:"), "{stop}");
    assert_eq!(ask(&client, "qAttached"), "0");
    let first = console.lock().processes.len();
    assert!(ask_all(&client, "R").is_empty());
    assert_eq!(console.lock().processes.len(), first + 1);
    assert!(ask(&client, "?").starts_with("T02thread:"));
    assert_eq!(ask(&client, "vRun;7a"), "E16");
    drop(client);
    host.stop();
}

#[test]
fn the_next_application() {
    let (console, host) = start();
    let server = &host.server;
    assert_eq!(server.offer_next_application(&console), Ok(4003));
    assert_eq!(
        server.offer_next_application(&console),
        Err(NextApplicationError::AlreadyOffered)
    );
    console.change(|state| {
        let id = state.start_process(b"next");
        state.waiting_application = Some(id);
    });
    server.attach_next_application(&console);
    let client = console.connect(4003);
    assert!(ask(&client, "?").starts_with("T02thread:"));
    // It is not possible to debug anything else there.
    assert_eq!(ask(&client, "!"), "");
    drop(client);
    host.stop();
}

#[test]
fn nobody_waits_for_an_application_that_did_not_start() {
    let (console, host) = start();
    host.server.offer_next_application(&console).unwrap();
    host.server.attach_next_application(&console);
    let client = console.connect(4003);
    client.receive();
    assert!(!client.is_open());
    // The other ports still work.
    let client = console.connect(4000);
    assert_eq!(ask(&client, "!"), "OK");
    drop(client);
    host.stop();
}

#[test]
fn a_broken_connection_frees_the_process() {
    let (console, host) = start();
    let client = attached(&console, &host);
    assert_eq!(ask(&client, &format!("Z0,{LOOP:x},4")), "OK");
    assert!(matches!(host.server.slot(1), Some(Slot::Attached { .. })));
    assert_eq!(host.server.connections(), 5);
    drop(client);
    console.settle();
    assert_eq!((host.server.slot(1), host.server.connections()), (None, 4));
    assert!(!is_debugged(&console, 1));
    let client = attached(&console, &host);
    assert_eq!(ask(&client, &format!("m{LOOP:x},4")), "004085e5");
    drop(client);
    host.stop();
}

#[test]
fn the_user_selects_processes() {
    let (console, host) = start();
    let server = &host.server;
    server.select(&console, 1);
    assert_eq!(server.slot(1), Some(Slot::Waiting { port: 4000 }));
    server.select(&console, 2);
    assert_eq!(server.slot(2), Some(Slot::Waiting { port: 4001 }));
    server.select(&console, 1);
    assert_eq!(server.slot(1), None);

    let client = console.connect(4001);
    client.receive();
    assert!(is_debugged(&console, 2));
    server.select(&console, 2);
    console.settle();
    assert!(!client.is_open() && !is_debugged(&console, 2));
    host.stop();
}

/// The original forgets the first process, which then never runs again.
#[test]
fn another_process_replaces_the_first() {
    let (console, host) = start();
    let client = console.connect(4000);
    assert_eq!(ask(&client, "!"), "OK");
    assert!(ask(&client, "vAttach;2").starts_with("T00thread:"));
    assert_eq!(ask(&client, &format!("Z2,{DATA:x},4")), "OK");
    assert!(ask(&client, "vAttach;3").starts_with("T00thread:"));
    assert!(!is_debugged(&console, 1) && is_debugged(&console, 2));
    for address in [DATA, DATA + 4] {
        assert_eq!(ask(&client, &format!("Z2,{address:x},4")), "OK");
    }
    drop(client);
    host.stop();
}

#[test]
fn clients_do_not_disturb_each_other() {
    let (console, host) = start();
    let clients = [4000, 4001, 4002].map(|port| console.connect(port));
    for (process, client) in (2..).zip(&clients) {
        assert_eq!(ask(client, "!"), "OK");
        assert!(ask(client, &format!("vAttach;{process}")).starts_with("T00"));
    }
    assert_eq!(ask(&clients[0], &format!("Z0,{LOOP:x},4")), "OK");
    assert_eq!(ask_all(&clients[1], "c").len(), 2);
    assert!(ask(&clients[0], "c").contains("swbreak"));
    assert_eq!(ask(&clients[2], &format!("m{DATA:x},4")), "01000000");
    // A port has one client, and there is no more for the rest.
    let other = console.connect(4000);
    other.receive();
    assert!(!other.is_open() && clients[0].is_open());
    drop((clients, other));
    host.stop();
}

#[test]
fn files() {
    let (console, host) = start();
    let client = attached(&console, &host);
    // "/new"
    assert_eq!(ask(&client, "vFile:open:2f6e6577,602,1ff"), "F3");
    assert_eq!(ask(&client, "vFile:pwrite:3,0,some text"), "F9");
    assert_eq!(ask(&client, "vFile:pread:3,4,5"), "F00000004;text");
    assert_eq!(ask(&client, "vFile:close:3"), "F0");
    assert_eq!(console.lock().files["/new"], b"some text");
    assert_eq!(ask(&client, "vFile:unlink:2f6e6577"), "F0");
    assert!(!console.lock().files.contains_key("/new"));
    assert_eq!(ask(&client, "vFile:open:2f6e6577,0,0"), "F-1,2");
    let long = "2f61".repeat(200);
    assert_eq!(ask(&client, &format!("vFile:open:{long},0,0")), "F-1,5b");
    drop(client);
    host.stop();
}

#[test]
fn descriptions() {
    let (console, host) = start();
    let client = attached(&console, &host);
    let read = |object: &str| {
        let mut all = String::new();
        loop {
            let answer = ask(&client, &format!("qXfer:{object}:{:x},100", all.len()));
            all.push_str(&answer[1..]);
            if answer.starts_with('l') {
                return all;
            }
        }
    };
    assert_eq!(
        read("features:read:target.xml"),
        include_str!("../../src/xml/target.xml")
    );
    assert!(read("osdata:read:processes").contains("longname"));
    assert_eq!(
        ask(&client, "qXfer:features:read:target.xml:ffffffff,ffffffff"),
        "l"
    );
    drop(client);
    host.stop();
}

#[test]
fn monitor_commands() {
    let (console, host) = start();
    let client = attached(&console, &host);
    assert!(ask_all(&client, "c").len() == 2);
    assert_eq!(monitor(&client, "wrong"), "Unrecognized command.\n");
    assert_eq!(
        monitor(&client, "getthreadpriority"),
        "Thread (0) priority: 0x41\n"
    );
    assert_eq!(ask(&client, "mfff00000,4"), "E0e");
    assert!(monitor(&client, "toggleextmemaccess").contains("enabled"));
    assert_eq!(ask(&client, "mfff00000,4").len(), 8);
    assert_eq!(ask(&client, "Mfff00000,1:00"), "OK");
    // For memory that does not exist, the original calls itself until the stack is full.
    assert_eq!(ask(&client, "Mfff02000,1:00"), "E0e");
    drop(client);
    host.stop();
}

#[test]
fn acknowledgments() {
    let (console, host) = start();
    let client = console.connect(4000);
    client.send(b"$!#22");
    assert_eq!(client.receive(), b"-");
    client.send(b"$!#21");
    assert_eq!(client.receive(), b"+$OK#9a");
    // The client did not understand that. The original sends it for ever.
    client.send(b"-");
    assert_eq!(client.receive(), b"$OK#9a");
    client.send(b"+");
    assert_eq!(client.receive(), b"");
    client.send(&frame(b"QStartNoAckMode"));
    assert_eq!(client.receive(), b"+$OK#9a");
    client.send(&[b"+", &frame(b"!")[..]].concat());
    assert_eq!(client.receive(), b"+$OK#9a");
    client.send(&frame(b"!"));
    assert_eq!(client.receive(), b"$OK#9a");
    drop(client);
    host.stop();
}

#[test]
fn stopping_frees_the_processes() {
    // The system stops the server without sockets, the user with them.
    for has_sockets in [false, true] {
        let (console, host) = start();
        let client = attached(&console, &host);
        assert_eq!(ask(&client, &format!("Z0,{LOOP:x},4")), "OK");
        if has_sockets {
            host.server.stop(&console);
            host.server.disconnect(&console);
        }
        host.stop();
        assert!(!client.is_open());
        assert!(!is_debugged(&console, 1));
    }
}

/// Whatever the network sends, the server goes on and helps the next client.
#[test]
fn survives_broken_packets() {
    let commands = [
        "qXfer:features:read:target.xml:",
        "qXfer:osdata:read:",
        "qRcmd,",
        "qSearch:memory:",
        "vFile:open:",
        "vFile:pread:",
        "vFile:pwrite:",
        "vCont;",
        "vAttach;",
        "vRun;",
        "vKill;",
        "m",
        "M",
        "X",
        "p",
        "P",
        "g",
        "G",
        "H",
        "T",
        "Z0,",
        "z2,",
        "c",
        "C",
        "D",
        "F",
        "R",
        "k",
        "?",
        "qThreadExtraInfo,",
        "qSupported:",
        "QCatchSyscalls:",
        "QPassSignals:",
        "!",
        "",
    ];
    let parts = [
        "0",
        "1",
        "ffffffff",
        "80000000",
        "100000000",
        "-1",
        ",",
        ";",
        ":",
        ":",
        "p2.",
        "p",
        "=",
        "*",
        "}",
        "}]",
        "10000c",
        "104000",
        "fff00000",
        "3fb",
        "400",
        "2f66696c65",
        "\0",
        "z",
        "4",
    ];
    for seed in 0..40 {
        let (console, host) = start();
        let mut random = Random::new(seed);
        for _ in 0..40 {
            if host.server.slot(1).is_none() {
                host.server.select(&console, 1);
            }
            let client = console.connect(4000);
            console.settle();
            for _ in 0..20 {
                let mut content = random.pick(&commands).as_bytes().to_vec();
                for _ in 0..random.below(9) {
                    content.extend(random.pick(&parts).as_bytes());
                }
                if random.below(12) == 0 {
                    let filler = random.next() as u8;
                    content.resize(content.len() + random.below(1100) as usize, filler);
                }
                let mut data = frame(&content);
                match random.below(12) {
                    0 => data.truncate(random.below(data.len() as u32) as usize),
                    1 => {
                        let index = random.below(data.len() as u32) as usize;
                        data[index] = random.next() as u8;
                    }
                    2 => data = (0..random.below(50)).map(|_| random.next() as u8).collect(),
                    3 => data.insert(0, random.pick(b"+-\x03$#")),
                    _ => {}
                }
                client.send(&data);
                client.receive();
                if !client.is_open() {
                    break;
                }
            }
            drop(client);
            console.settle();
        }
        let client = console.connect(4000);
        console.settle();
        assert_eq!(ask(&client, "!"), "OK", "seed {seed}");
        drop(client);
        host.stop();
    }
}
