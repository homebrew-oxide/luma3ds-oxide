// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2022 Aurora Wright, TuxSH
//! Menus and how to move through them.

use core::fmt::{self, Display, Formatter};

use ctru_services::hid::Keys;
use ctru_sys::sync::OnceLock;
use ctru_sys::thread::{Stack, StaticThread};
use ctru_sys::{svc, tls};
use luma_module::require;

use crate::canvas::{Canvas, Color, SPACING_Y};
use crate::overlay::{self, Overlay};
use crate::tasks::SYSTEM_CORE;
use crate::{config_file, input, new_3ds, settings, status, system};

/// A list of entries.
#[derive(Debug)]
pub struct Menu {
    pub title: &'static str,
    /// At least one of them has to be visible.
    pub items: &'static [Item],
}

/// One entry of a menu.
#[doc(alias = "MenuItem")]
#[derive(Clone, Copy, Debug)]
pub struct Item {
    title: Title,
    action: Action,
    is_visible: fn() -> bool,
}

#[derive(Clone, Copy, Debug)]
enum Title {
    Fixed(&'static str),
    Current(fn(&mut Formatter<'_>) -> fmt::Result),
}

#[doc(alias = "MenuItemAction")]
#[derive(Clone, Copy, Debug)]
enum Action {
    Run(fn(&Overlay)),
    Open(&'static Menu),
}

impl Item {
    /// Runs `action` on an empty screen. The menu comes back when it returns.
    pub const fn run(title: &'static str, action: fn(&Overlay)) -> Self {
        Self::new(Title::Fixed(title), Action::Run(action))
    }

    /// Like [`Self::run`] with a title that tells the current state. It is written each time the
    /// menu is drawn.
    pub const fn run_with_state(
        title: fn(&mut Formatter<'_>) -> fmt::Result,
        action: fn(&Overlay),
    ) -> Self {
        Self::new(Title::Current(title), Action::Run(action))
    }

    pub const fn open(title: &'static str, menu: &'static Menu) -> Self {
        Self::new(Title::Fixed(title), Action::Open(menu))
    }

    const fn new(title: Title, action: Action) -> Self {
        Self {
            title,
            action,
            is_visible: || true,
        }
    }

    /// Leaves the entry out while `is_visible` returns false.
    #[must_use]
    pub const fn visible_if(self, is_visible: fn() -> bool) -> Self {
        Self { is_visible, ..self }
    }
}

impl Display for Title {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::Fixed(title) => f.write_str(title),
            Self::Current(title) => title(f),
        }
    }
}

/// How many menus can lie between the open one and the first.
const DEPTH: usize = 8;

/// The open menu and the way back.
struct Position {
    menu: &'static Menu,
    selected: usize,
    before: [Option<(&'static Menu, usize)>; DEPTH],
    depth: usize,
}

impl Position {
    fn new(menu: &'static Menu) -> Self {
        let mut this = Self {
            menu,
            selected: 0,
            before: [None; DEPTH],
            depth: 0,
        };
        if !(menu.items[0].is_visible)() {
            this.advance(1);
        }
        this
    }

    /// Goes one visible entry up or down, from the last to the first.
    #[doc(alias = "menuAdvanceCursor")]
    fn advance(&mut self, step: isize) {
        let count = self.menu.items.len() as isize;
        loop {
            self.selected = (self.selected as isize + step).rem_euclid(count) as usize;
            if (self.menu.items[self.selected].is_visible)() {
                return;
            }
        }
    }

    fn enter(&mut self, menu: &'static Menu) {
        self.before[self.depth] = Some((self.menu, self.selected));
        self.depth += 1;
        (self.menu, self.selected) = (menu, 0);
    }

    /// Returns whether there was a menu before this one.
    fn leave(&mut self) -> bool {
        let before = self
            .depth
            .checked_sub(1)
            .and_then(|depth| self.before[depth]);
        if let Some((menu, selected)) = before {
            self.depth -= 1;
            (self.menu, self.selected) = (menu, selected);
        }
        before.is_some()
    }

    fn draw(&self, canvas: &mut Canvas) {
        canvas.print(10, 10, Color::TITLE, self.menu.title);
        let items = self.menu.items.iter().enumerate();
        let visible = items.filter(|(_, item)| (item.is_visible)());
        for ((index, item), y) in visible.zip((30..).step_by(SPACING_Y as usize)) {
            canvas.print(30, y, Color::WHITE, item.title);
            let mark = if index == self.selected { b'>' } else { b' ' };
            canvas.character(10, y, Color::TITLE, mark);
        }
    }
}

#[doc(alias = "menuDraw")]
fn draw(overlay: &Overlay, position: &Position) {
    let battery = status::battery();
    let mut screen = overlay.lock();
    position.draw(&mut screen);
    status::draw(&mut screen, battery);
    screen.flush();
}

/// Shows `root` until the user leaves it or menus have to close.
#[doc(alias = "menuShow")]
pub fn show(overlay: &Overlay, root: &'static Menu) {
    let set_repeat = |delay, interval| {
        if let Some(hid) = &mut overlay::state().hid {
            hid.set_repeat_parameters(delay, interval);
        }
    };
    let combo = Keys::from_bits_retain(settings::menu_combo());
    let mut position = Position::new(root);
    overlay::clear_close_request();

    overlay.clear();
    // The buttons that opened the menu are still held.
    set_repeat(0, 0);
    draw(overlay, &position);

    let mut is_combo_released = false;
    loop {
        let pressed = input::wait_timeout(1000);
        if !is_combo_released && !input::held().contains(combo) {
            is_combo_released = true;
            set_repeat(200, 100);
        }

        if pressed.contains(Keys::A) {
            overlay.clear();
            match position.menu.items[position.selected].action {
                Action::Run(action) => action(overlay),
                Action::Open(menu) => position.enter(menu),
            }
            if overlay::is_close_requested() || !overlay.is_open() {
                return;
            }
            overlay.clear();
        } else if pressed.contains(Keys::B) {
            // Otherwise the program would see the button.
            while position.depth == 0 && input::held().contains(Keys::B) {}
            overlay.clear();
            if !position.leave() {
                return;
            }
        } else if pressed.intersects(Keys::DOWN) {
            position.advance(1);
        } else if pressed.intersects(Keys::UP) {
            position.advance(-1);
        }
        draw(overlay, &position);
        if system::should_close() || overlay::is_close_requested() {
            return;
        }
    }
}

static STACK: Stack<0x3000> = Stack::new();
static THREAD: StaticThread = StaticThread::new(&STACK);

/// What the thread of the menu works with.
#[derive(Clone, Copy, Debug)]
pub struct Main {
    pub root: &'static Menu,
    /// Runs twenty times a second while the menu is closed.
    pub each_round: fn(),
}

static MAIN: OnceLock<Main> = OnceLock::new();

/// Starts the thread that opens the menu when its buttons are pressed.
#[doc(alias = "menuCreateThread")]
pub fn start(main: Main) {
    require(MAIN.set(main));
    require(THREAD.start(52, SYSTEM_CORE, || {
        tls::set_srv_non_blocking(true);
        if let Some(main) = MAIN.get() {
            run(main);
        }
    }));
}

/// Waits until the thread has ended, which it does after [`system::terminate`].
pub fn join() {
    THREAD.join_timeout(svc::WAIT_FOREVER);
}

#[doc(alias = "menuThreadMain")]
fn run(main: &Main) {
    const SERVICES: [&str; 5] = ["ac:u", "hid:USER", "gsp::Gpu", "gsp::Lcd", "cdc:CHK"];

    let system = system::get();
    while !SERVICES.iter().all(|name| system.has_service(name)) {
        svc::sleep_thread(250_000_000);
    }
    new_3ds::start();
    new_3ds::update();
    // The console may have started before this thread.
    settings::restore();
    input::start();
    status::read_screen_types();

    while !system::is_terminating() {
        svc::sleep_thread(50_000_000);
        if system::should_close() {
            continue;
        }
        (main.each_round)();
        let combo = Keys::from_bits_retain(settings::menu_combo());
        if input::held().contains(combo)
            && !system::is_menu_blocked()
            && let Some(overlay) = Overlay::open()
        {
            new_3ds::update();
            show(&overlay, main.root);
        }
        if settings::take_save_request() {
            // The user has not asked for it, so there is nothing to show.
            let _ = config_file::save();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    static INNER: Menu = Menu {
        title: "Inner",
        items: &[Item::run("Only", |_| {})],
    };
    static ROOT: Menu = Menu {
        title: "Root",
        items: &[
            Item::run("Hidden", |_| {}).visible_if(|| false),
            Item::run("First", |_| {}),
            Item::run("Hidden", |_| {}).visible_if(|| false),
            Item::open("Inner...", &INNER),
            Item::run_with_state(|f| write!(f, "State: {}", 1), |_| {}),
        ],
    };

    #[test]
    fn skips_hidden_entries() {
        let mut position = Position::new(&ROOT);
        assert_eq!(position.selected, 1);
        position.advance(1);
        assert_eq!(position.selected, 3);
        position.advance(1);
        position.advance(1);
        assert_eq!(position.selected, 1);
        position.advance(-1);
        assert_eq!(position.selected, 4);
    }

    #[test]
    fn remembers_the_way_back() {
        let mut position = Position::new(&ROOT);
        position.advance(1);
        position.enter(&INNER);
        assert_eq!((position.menu.title, position.selected), ("Inner", 0));
        assert!(position.leave());
        assert_eq!((position.menu.title, position.selected), ("Root", 3));
        assert!(!position.leave());
    }

    #[test]
    fn draws_only_visible_entries() {
        let (mut drawn, mut expected) = (Canvas::new(), Canvas::new());
        Position::new(&ROOT).draw(&mut drawn);
        expected.print(10, 10, Color::TITLE, "Root");
        for (y, title) in [(30, "First"), (41, "Inner..."), (52, "State: 1")] {
            expected.print(30, y, Color::WHITE, title);
        }
        expected.character(10, 30, Color::TITLE, b'>');
        expected.character(10, 41, Color::TITLE, b' ');
        expected.character(10, 52, Color::TITLE, b' ');
        assert!(drawn.pixels() == expected.pixels());
    }
}
