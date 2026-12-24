// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2022 Aurora Wright, TuxSH
//! The list of processes. Without a debugger it opens the memory of a process.

use core::fmt::{self, Display, Formatter};
use core::net::Ipv4Addr;

use ctru_services::hid::Keys;
use ctru_sys::os::SYSCLOCK_ARM11;
use ctru_sys::svc;
use luma_abi::svc::SystemInfo;

use crate::canvas::{Canvas, Color, SPACING_X, SPACING_Y, WIDTH};
use crate::format::{Name, Text};
use crate::memory::process_name;
use crate::overlay::Overlay;
use crate::{input, memory_viewer, network, system};

#[doc(alias = "PROCESSES_PER_MENU_PAGE")]
const PAGE: usize = 18;
/// Most processes that the list can hold.
const PROCESSES: usize = 0x40;

/// What a debugger does with a process.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    /// Nothing.
    Free,
    /// The process has a place, but there is neither a port nor a client yet.
    Reserved,
    /// Clients can connect to the port.
    Waiting { port: u16 },
    /// A client debugs the process.
    Attached { client: Ipv4Addr },
}

/// The debugger, as long as it runs.
pub trait Debugger {
    fn target(&self, process: u32) -> Target;

    /// The list is drawn again when this value changes. The number of connections does.
    fn connections(&self) -> usize;

    /// The user chose a process that still runs. Offers it to clients, or ends that.
    fn select(&self, process: u32);
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Process {
    id: u32,
    name: [u8; 8],
    /// Milliseconds since the start of the console.
    creation_time: u32,
    /// It has ended, but something still has a handle to it.
    is_zombie: bool,
}

/// Shows the processes until B is pressed. `debugger` returns `None` while no debugger runs.
#[doc(alias = "RosalinaMenu_ProcessList")]
pub fn show(overlay: &Overlay, debugger: fn() -> Option<&'static dyn Debugger>) {
    let is_release = system::info(SystemInfo::IS_RELEASE) != 0;
    show_with(overlay, debugger, is_release, fetch);
}

fn show_with(
    overlay: &Overlay,
    debugger: fn() -> Option<&'static dyn Debugger>,
    is_release: bool,
    fetch: impl Fn(&mut [Process; PROCESSES]) -> usize,
) {
    let connections = || debugger().map_or(0, |debugger| debugger.connections());
    let mut processes = [Process::default(); PROCESSES];
    let mut position = Position::default();
    let mut drawn_page = 0;
    position.count = fetch(&mut processes);

    while !system::should_close() {
        let drawn_connections = connections();
        {
            let mut screen = overlay.lock();
            if position.page() != drawn_page {
                screen.clear();
            }
            draw(&mut screen, &processes, position, debugger(), is_release);
            screen.flush();
        }
        drawn_page = position.page();

        let pressed = loop {
            let pressed = input::wait_timeout(50);
            if !pressed.is_empty() || system::should_close() || connections() != drawn_connections {
                break pressed;
            }
            let before = processes;
            position.count = fetch(&mut processes);
            if processes != before {
                break pressed;
            }
        };
        if pressed.contains(Keys::B) {
            return;
        }
        if pressed.contains(Keys::A) {
            let process = &processes[position.selected];
            match debugger() {
                Some(debugger) if !process.is_zombie => debugger.select(process.id),
                _ => memory_viewer::show(overlay, &process.name),
            }
        }
        position.press(pressed);
    }
}

/// Updates the list and returns the number of processes. An entry of a process that ends meanwhile
/// stays as it is.
#[doc(alias = "ProcessListMenu_FetchInfo")]
fn fetch(processes: &mut [Process; PROCESSES]) -> usize {
    let mut ids = [0; PROCESSES];
    let count = svc::process_list(&mut ids).unwrap_or(0).min(PROCESSES);
    for (process, &id) in processes.iter_mut().zip(&ids[..count]) {
        let Ok(handle) = svc::open_process(id) else {
            continue;
        };
        let ticks = svc::handle_info(handle.raw(), 0).unwrap_or(0);
        *process = Process {
            id,
            name: process_name(handle.raw()).unwrap_or_default(),
            creation_time: (1000 * ticks / i64::from(SYSCLOCK_ARM11)) as u32,
            is_zombie: svc::wait_synchronization(handle.raw(), 0).0 == 0,
        };
    }
    count
}

#[derive(Clone, Copy, Default)]
struct Position {
    selected: usize,
    count: usize,
}

impl Position {
    const fn page(self) -> usize {
        self.selected / PAGE
    }

    fn press(&mut self, pressed: Keys) {
        let last = self.count.saturating_sub(1);
        let selected = if pressed.contains(Keys::A) {
            self.selected
        } else if pressed.intersects(Keys::DOWN) {
            self.selected + 1
        } else if pressed.intersects(Keys::UP) {
            self.selected.checked_sub(1).unwrap_or(last)
        } else if pressed.intersects(Keys::LEFT) {
            self.selected.checked_sub(PAGE).unwrap_or(last)
        } else if pressed.intersects(Keys::RIGHT) {
            if self.selected + PAGE < self.count {
                self.selected + PAGE
            } else if last / PAGE == self.page() {
                self.selected % PAGE
            } else {
                last
            }
        } else {
            self.selected
        };
        self.selected = if selected < self.count { selected } else { 0 };
    }
}

fn draw(
    canvas: &mut Canvas,
    processes: &[Process],
    position: Position,
    debugger: Option<&dyn Debugger>,
    is_release: bool,
) {
    canvas.print(10, 10, Color::TITLE, "Process list");
    if debugger.is_some() {
        let address = network::address().unwrap_or(Ipv4Addr::UNSPECIFIED);
        let text = Text::<15>::new(address);
        let x = WIDTH - 10 - SPACING_X * text.as_bytes().len() as u32;
        canvas.print(x, 10, Color::WHITE, text.as_str());
    }
    let page = processes[..position.count].iter().enumerate();
    let page = page.skip(position.page() * PAGE).take(PAGE);
    for ((index, process), y) in page.zip((30..).step_by(SPACING_Y as usize)) {
        let line = Line {
            process,
            target: debugger.map(|debugger| debugger.target(process.id)),
            is_release,
        };
        canvas.print(30, y, Color::WHITE, line);
        let is_selected = index == position.selected;
        let mark = if is_selected { b'>' } else { b' ' };
        canvas.character(10, y, Color::TITLE, mark);
    }
}

struct Line<'a> {
    process: &'a Process,
    /// `None` without a debugger.
    target: Option<Target>,
    is_release: bool,
}

impl Display for Line<'_> {
    #[doc(alias = "ProcessListMenu_FormatInfoLine")]
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        let process = self.process;
        f.write_str(match self.target {
            None => "",
            Some(Target::Free) => "( ) ",
            Some(Target::Attached { .. }) if !process.is_zombie => "(A) ",
            Some(Target::Waiting { .. }) if !process.is_zombie => "(W) ",
            Some(_) => "(x) ",
        })?;
        write!(f, "{:<4}    {:8}    ", process.id, Name(&process.name))?;
        match self.target {
            _ if process.is_zombie => f.write_str("Zombie"),
            Some(Target::Attached { client }) => write!(f, "Remote: {client}"),
            Some(Target::Waiting { port }) => write!(f, "Port: {port}             "),
            None | Some(Target::Free) if !self.is_release => {
                writeln!(f, "{}ms               ", process.creation_time)
            }
            // What was there before is erased.
            _ => write!(f, "{:23}", ""),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::assert_page;

    struct TestDebugger;

    impl Debugger for TestDebugger {
        fn target(&self, process: u32) -> Target {
            match process {
                1 => Target::Attached {
                    client: Ipv4Addr::new(192, 168, 1, 10),
                },
                2 => Target::Waiting { port: 4001 },
                _ => Target::Free,
            }
        }

        fn connections(&self) -> usize {
            0
        }

        fn select(&self, _: u32) {}
    }

    struct Reserved;

    impl Debugger for Reserved {
        fn target(&self, process: u32) -> Target {
            match process {
                2 => Target::Reserved,
                _ => TestDebugger.target(process),
            }
        }

        fn connections(&self) -> usize {
            0
        }

        fn select(&self, _: u32) {}
    }

    fn fill(processes: &mut [Process; PROCESSES], count: usize) -> usize {
        for (process, index) in processes[..count].iter_mut().zip(0..) {
            let mut name = [0; 8];
            name[..1 + index % 8].fill(b'a' + (index % 26) as u8);
            let ticks = index as i64 * 123_456_789;
            *process = Process {
                id: (index * index + 1) as u32,
                name,
                creation_time: (1000 * ticks / i64::from(SYSCLOCK_ARM11)) as u32,
                is_zombie: index == 5,
            };
        }
        count
    }

    #[test]
    fn looks_like_the_original() {
        let check = |name, count, debugger| {
            assert_page(name, |overlay| {
                show_with(overlay, debugger, false, |processes| fill(processes, count));
            });
        };
        check("list", 45, || None);
        check("short_list", 5, || None);
        check("debugger", 8, || Some(&TestDebugger));
        check("reserved", 8, || Some(&Reserved));
    }
}
