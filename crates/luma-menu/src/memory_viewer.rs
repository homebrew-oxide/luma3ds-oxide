// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2022 Aurora Wright, TuxSH
//! Shows and changes the memory of a process.

use core::sync::atomic::{AtomicBool, Ordering::*};

use ctru_services::hid::Keys;
use ctru_sys::{Result, os, svc};

use crate::canvas::{Canvas, Color, SPACING_X, SPACING_Y};
use crate::files::{self, LumaFile};
use crate::format::{CalendarTime, Name};
use crate::memory::{ProcessMemory, open_process};
use crate::overlay::Overlay;
use crate::{input, system};

const ROWS: u32 = 0x10;
const ROW_SIZE: u32 = 0x10;
/// The longest text to search for fills the screen.
const PATTERN_SIZE: usize = (ROWS * ROW_SIZE) as usize;

const HEAP_ADDRESS: u32 = 0x0800_0000;

/// Shows bytes as characters. Stays for the next process.
static IS_ASCII: AtomicBool = AtomicBool::new(false);

/// Lets the user look at the program and the heap of the process `name`, until B is pressed.
#[doc(alias = "ProcessListMenu_MemoryViewer")]
pub(crate) fn show(overlay: &Overlay, name: &[u8; 8]) {
    let Ok(process) = open_process(name) else {
        return;
    };
    let program = ProcessMemory::map_program(process.raw()).ok();
    let heap = svc::query_process_memory(process.raw(), HEAP_ADDRESS)
        .and_then(|info| ProcessMemory::map(process.raw(), HEAP_ADDRESS, info.size, HEAP_ADDRESS))
        .ok();
    let program = program.as_ref().map(|(memory, layout)| Area {
        memory,
        start: layout.address,
        shown_start: memory.address(),
    });
    let heap = heap.as_ref().map(|memory| Area {
        memory,
        start: HEAP_ADDRESS,
        shown_start: HEAP_ADDRESS,
    });
    if let Some(mut viewer) = Viewer::new(name, program, heap) {
        viewer.show(overlay);
    }
}

/// Memory that can be shown.
trait Memory {
    fn size(&self) -> u32;
    fn read(&self, offset: u32) -> u8;
    fn write(&self, offset: u32, value: u8);
    fn find(&self, start: u32, bytes: &[u8]) -> Option<u32>;
    fn save(&self, file: &mut LumaFile) -> Result;
}

impl Memory for ProcessMemory {
    fn size(&self) -> u32 {
        self.size()
    }

    fn read(&self, offset: u32) -> u8 {
        self.read(offset)
    }

    fn write(&self, offset: u32, value: u8) {
        self.write(offset, value);
    }

    fn find(&self, start: u32, bytes: &[u8]) -> Option<u32> {
        self.find(start, bytes)
    }

    fn save(&self, file: &mut LumaFile) -> Result {
        self.save(0..self.size(), file)
    }
}

#[derive(Clone, Copy)]
struct Area<'a> {
    memory: &'a dyn Memory,
    /// Address in the process.
    start: u32,
    /// Address that is shown. It differs for programs at an unusual one.
    shown_start: u32,
}

/// What the direction keys move in.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Memory,
    Address,
    Pattern,
}

struct Viewer<'a> {
    name: &'a [u8; 8],
    program: Option<Area<'a>>,
    heap: Option<Area<'a>>,
    area: Area<'a>,
    mode: Mode,
    is_editing: bool,
    first_row: u32,
    /// Offset of the selected byte for each mode.
    selected: [u32; 3],
    address: [u8; 4],
    pattern: [u8; PATTERN_SIZE],
    pattern_size: u32,
}

impl<'a> Viewer<'a> {
    fn new(name: &'a [u8; 8], program: Option<Area<'a>>, heap: Option<Area<'a>>) -> Option<Self> {
        Some(Self {
            name,
            program,
            heap,
            area: heap.or(program)?,
            mode: Mode::Memory,
            is_editing: false,
            first_row: 0,
            selected: [0; 3],
            address: [0; 4],
            pattern: [0; PATTERN_SIZE],
            pattern_size: 1,
        })
    }

    fn show(&mut self, overlay: &Overlay) {
        overlay.clear();
        loop {
            if self.mode == Mode::Memory {
                self.scroll();
            }
            {
                let mut screen = overlay.lock();
                self.draw(&mut screen);
                screen.flush();
            }
            let pressed = input::wait_timeout(1000);
            if !self.press(overlay, pressed) || system::should_close() {
                break;
            }
        }
        overlay.clear();
    }

    /// Number of bytes that the current mode shows.
    fn size(&self) -> u32 {
        match self.mode {
            Mode::Memory => self.area.memory.size(),
            Mode::Address => self.address.len() as u32,
            Mode::Pattern => self.pattern_size,
        }
    }

    fn selected(&mut self) -> &mut u32 {
        &mut self.selected[self.mode as usize]
    }

    fn byte(&self, offset: u32) -> u8 {
        match self.mode {
            Mode::Memory => self.area.memory.read(offset),
            Mode::Address => self.address[offset as usize],
            Mode::Pattern => self.pattern[offset as usize],
        }
    }

    /// Returns whether the viewer stays open.
    fn press(&mut self, overlay: &Overlay, pressed: Keys) -> bool {
        if pressed.contains(Keys::A) {
            self.is_editing = !self.is_editing;
        } else if pressed.contains(Keys::X) {
            if self.mode == Mode::Address {
                self.mode = Mode::Memory;
                self.jump();
            } else {
                self.mode = Mode::Address;
                let selected = self.selected[Mode::Memory as usize];
                self.address = (self.area.shown_start + selected).to_be_bytes();
            }
        } else if pressed.contains(Keys::Y) {
            if self.mode == Mode::Pattern {
                self.mode = Mode::Memory;
                self.search();
            } else {
                self.mode = Mode::Pattern;
            }
        } else if pressed.contains(Keys::SELECT) {
            overlay.clear();
            dump(overlay, self.name, self.area);
            overlay.clear();
        } else if pressed.contains(Keys::START) {
            IS_ASCII.fetch_xor(true, Relaxed);
        }

        if self.is_editing {
            self.edit(pressed);
        } else {
            self.move_or_switch(pressed);
        }

        if pressed.contains(Keys::B) {
            if self.mode == Mode::Memory {
                return false;
            }
            self.mode = Mode::Memory;
            self.is_editing = false;
        }
        let last = self.size() - 1;
        let selected = self.selected();
        *selected = (*selected).min(last);
        true
    }

    fn edit(&mut self, pressed: Keys) {
        let change = if pressed.intersects(Keys::LEFT) {
            0x10
        } else if pressed.intersects(Keys::RIGHT) {
            0xF0
        } else if pressed.intersects(Keys::UP) {
            1
        } else if pressed.intersects(Keys::DOWN) {
            0xFF
        } else {
            return;
        };
        let offset = *self.selected();
        // A jump may have left the memory in the same moment.
        if offset >= self.size() {
            return;
        }
        let value = self.byte(offset).wrapping_add(change);
        match self.mode {
            Mode::Memory => self.area.memory.write(offset, value),
            Mode::Address => self.address[offset as usize] = value,
            Mode::Pattern => self.pattern[offset as usize] = value,
        }
    }

    fn move_or_switch(&mut self, pressed: Keys) {
        let size = self.size();
        let selected = self.selected();
        let mut back = |step| *selected -= if *selected >= step { step } else { 0 };
        if pressed.intersects(Keys::LEFT) {
            back(1);
        } else if pressed.intersects(Keys::UP) {
            back(ROW_SIZE);
        } else if pressed.intersects(Keys::RIGHT | Keys::DOWN) {
            let step = if pressed.intersects(Keys::RIGHT) {
                1
            } else {
                ROW_SIZE
            };
            // In a short text the difference wraps around, and the cursor goes to its end.
            if *selected < size.wrapping_sub(step) {
                *selected += step;
            }
        } else if pressed.contains(Keys::L) {
            match self.mode {
                Mode::Memory => self.open(self.heap),
                Mode::Address => {}
                Mode::Pattern if self.pattern_size == 1 => self.pattern_size = PATTERN_SIZE as u32,
                Mode::Pattern => self.pattern_size -= 1,
            }
        } else if pressed.contains(Keys::R) {
            match self.mode {
                Mode::Memory => self.open(self.program),
                Mode::Address => {}
                Mode::Pattern => self.pattern_size = self.pattern_size % PATTERN_SIZE as u32 + 1,
            }
        }
    }

    fn open(&mut self, area: Option<Area<'a>>) {
        if let Some(area) = area {
            self.area = area;
            self.selected[Mode::Memory as usize] = 0;
        }
    }

    /// Goes to the address, or to the end if it is not in the memory.
    #[doc(alias = "finishJumping")]
    fn jump(&mut self) {
        let address = u32::from_be_bytes(self.address);
        let contains = |area: &Area<'_>| address.wrapping_sub(area.start) < area.memory.size();
        let area = self.program.filter(contains);
        self.open(area.or(self.heap.filter(contains)));
        *self.selected() = address.wrapping_sub(self.area.shown_start);
        self.first_row = self.rows();
    }

    /// Goes to the next place that has the bytes, or to the end if there is none.
    #[doc(alias = "finishSearching")]
    fn search(&mut self) {
        let pattern = &self.pattern[..self.pattern_size as usize];
        let memory = self.area.memory;
        let selected = &mut self.selected[Mode::Memory as usize];
        if memory.size() - *selected >= self.pattern_size {
            *selected = memory.find(*selected, pattern).unwrap_or(u32::MAX);
        }
    }

    fn rows(&self) -> u32 {
        self.area.memory.size() / ROW_SIZE
    }

    /// Moves as little as needed to show the selected byte.
    #[doc(alias = "handleScrolling")]
    fn scroll(&mut self) {
        let row = self.selected[Mode::Memory as usize] / ROW_SIZE;
        let first = self.first_row.clamp(row.saturating_sub(ROWS - 1), row);
        self.first_row = first.min(self.rows() - ROWS);
    }

    fn draw(&mut self, canvas: &mut Canvas) {
        const HELP_Y: u32 = 30;
        const AREA_Y: u32 = HELP_Y + SPACING_Y;
        const ROWS_Y: u32 = AREA_Y + SPACING_Y + 6;

        let mark = |canvas: &mut Canvas, column, y, color, text: &str| {
            canvas.print(10 + SPACING_X * column, y, color, text);
        };
        canvas.print(10, 10, Color::TITLE, "Memory viewer");
        let help = "D-PAD to move, X to jump, Y to search, A to edit.";
        canvas.print(10, HELP_Y, Color::WHITE, help);
        let (column, text) = match self.mode {
            Mode::Memory => (9, "move"),
            Mode::Address => (20, "jump"),
            Mode::Pattern => (31, "search"),
        };
        mark(canvas, column, HELP_Y, Color::GREEN, text);
        if self.is_editing {
            mark(canvas, 44, HELP_Y, Color::RED, "edit");
        }

        let is_ascii = IS_ASCII.load(Relaxed);
        if self.program.is_some() && self.heap.is_some() {
            let help = "Press L or R to switch between heap and code.";
            canvas.print(10, AREA_Y, Color::WHITE, help);
            let (column, text) = if self.area.shown_start == HEAP_ADDRESS {
                (31, "heap")
            } else {
                (40, "code")
            };
            mark(canvas, column, AREA_Y, Color::GREEN, text);
        } else {
            let help = "SELECT to dump memory, START to toggle ASCII view.";
            canvas.print(10, AREA_Y, Color::WHITE, help);
            if is_ascii {
                mark(canvas, 39, AREA_Y, Color::GREEN, "ASCII");
            }
        }

        let (first_row, start) = if self.mode == Mode::Memory {
            (self.first_row, self.area.shown_start)
        } else {
            (0, 0)
        };
        let (size, selected) = (self.size(), *self.selected());
        for row in 0..ROWS {
            let y = ROWS_Y + row * SPACING_Y;
            let offset = (first_row + row) * ROW_SIZE;
            canvas.print(
                10,
                y,
                Color::TITLE,
                format_args!("{:08x} | ", start + offset),
            );
            for (column, offset) in (0..ROW_SIZE).zip(offset..) {
                let gap = if column >= ROW_SIZE / 2 { 10 } else { 0 };
                let x = 10 + 66 + column * 14 + gap;
                if offset >= size {
                    canvas.print(x, y, Color::WHITE, "  ");
                    continue;
                }
                let color = match (offset == selected, self.is_editing) {
                    (true, true) => Color::RED,
                    (true, false) => Color::GREEN,
                    (false, _) => Color::WHITE,
                };
                let byte = self.byte(offset);
                if is_ascii {
                    let is_shown = matches!(byte, b' '..=b'~');
                    let character = char::from(if is_shown { byte } else { b'-' });
                    canvas.print(x, y, color, format_args!("{character} "));
                } else {
                    canvas.print(x, y, color, format_args!("{byte:02x}"));
                }
            }
        }
    }
}

/// Writes the memory to a file and shows whether that worked.
#[doc(alias = "ProcessListMenu_DumpMemory")]
fn dump(overlay: &Overlay, name: &[u8; 8], area: Area<'_>) {
    const TITLE: &str = "Memory dump";
    const WAIT: &str = "Please wait, this may take a while...";

    {
        let mut screen = overlay.lock();
        screen.print(10, 10, Color::TITLE, TITLE);
        screen.print(10, 30, Color::WHITE, WAIT);
        screen.flush();
    }
    let result = save(name, area);
    overlay.show(|canvas| {
        canvas.print(10, 10, Color::TITLE, TITLE);
        canvas.print(10, 30, Color::WHITE, format_args!("{:1$}", "", WAIT.len()));
        match result {
            Ok(()) => canvas.print(10, 30, Color::WHITE, "Operation succeeded."),
            Err(code) => {
                let text = format_args!("Operation failed (0x{:08x}).", code.0);
                canvas.print(10, 30, Color::WHITE, text)
            }
        };
        canvas.print(10, 30 + SPACING_Y, Color::WHITE, "Press B to go back.");
    });
}

fn save(name: &[u8; 8], area: Area<'_>) -> Result {
    // If this fails, creating the file fails as well.
    let _ = files::create_folders(&[c"/luma/dumps", c"/luma/dumps/memory"]);
    let time = CalendarTime::new(os::time());
    let mut file = LumaFile::create(format_args!(
        "/luma/dumps/memory/{}_0x{:08x}_{:04}-{:02}-{:02}T{:02}-{:02}-{:02}.bin",
        Name(name),
        area.shown_start,
        time.year,
        time.month,
        time.day,
        time.hour,
        time.minute,
        time.second,
    ))?;
    area.memory.save(&mut file)?;
    file.close()
}

#[cfg(test)]
mod tests {
    extern crate std;

    use core::cell::Cell;
    use std::vec::Vec;

    use super::*;
    use crate::testing::assert_page;

    impl Memory for Vec<Cell<u8>> {
        fn size(&self) -> u32 {
            self.len() as u32
        }

        fn read(&self, offset: u32) -> u8 {
            self[offset as usize].get()
        }

        fn write(&self, offset: u32, value: u8) {
            self[offset as usize].set(value);
        }

        fn find(&self, start: u32, bytes: &[u8]) -> Option<u32> {
            let bytes: Vec<_> = bytes.iter().copied().map(Cell::new).collect();
            let mut windows = self[start as usize..].windows(bytes.len());
            windows
                .position(|window| window == bytes)
                .map(|offset| start + offset as u32)
        }

        fn save(&self, _: &mut LumaFile) -> Result {
            unreachable!()
        }
    }

    fn check(name: &str, program_size: usize, heap_size: usize) {
        // The bytes take turns.
        let mut state = 1u32;
        let mut next = || {
            state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            Cell::new((state >> 16) as u8)
        };
        let (mut heap, mut program) = (Vec::new(), Vec::new());
        for _ in 0..0x2000 {
            heap.push(next());
            program.push(next());
        }
        heap.truncate(heap_size);
        program.truncate(program_size);
        let area = |memory, start, shown_start| Area {
            memory,
            start,
            shown_start,
        };
        let program = (program_size != 0).then(|| area(&program, 0x1400_0000, 0x0810_0000));
        let heap = (heap_size != 0).then(|| area(&heap, HEAP_ADDRESS, HEAP_ADDRESS));
        assert_page(name, |overlay| {
            let viewer = Viewer::new(b"process\0", program, heap);
            viewer.unwrap().show(overlay);
        });
    }

    /// One test, because the pages share the choice between numbers and characters.
    #[test]
    fn looks_like_the_original() {
        for name in ["viewer", "scrolling", "jump", "search"] {
            check(name, 0x1000, 0x2000);
        }
        check("program_only", 0x1000, 0);
        check("heap_only", 0, 0x1000);
    }
}
