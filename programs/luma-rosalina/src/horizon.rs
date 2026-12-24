// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! Starts the threads and reacts to what happens to the system.

use ctru_services::ptmsysm::{NotificationId, PtmSysm};
use ctru_sys::svc;
use luma_menu::menu::{self, Item, Main, Menu};
use luma_menu::{
    about, config_file, error_display, filters, input, input_redirection, miscellaneous, network,
    new_3ds, power, process_list, screenshot, settings, sleep, system, system_config, tasks,
};
use luma_module::require;
use luma_module::services::{self, Handler, Message, TERMINATE};

#[doc(alias = "rosalinaMenu")]
static MENU: Menu = Menu {
    title: "Rosalina menu",
    items: &[
        screenshot::ITEM,
        filters::ITEM,
        luma_cheats::menu::ITEM,
        luma_plugin::ITEM,
        new_3ds::ITEM,
        Item::run("Process list", |overlay| {
            process_list::show(overlay, luma_gdb::running)
        }),
        luma_gdb::ITEM,
        system_config::ITEM,
        miscellaneous::ITEM,
        config_file::SAVE_ITEM,
        power::HOME_ITEM,
        power::POWER_ITEM,
        about::SYSTEM_ITEM,
        about::CREDITS_ITEM,
        about::DEBUG_ITEM,
    ],
};

const SHELL_OPENED: u32 = 0x213;
const SHELL_CLOSED: u32 = 0x214;
/// The process manager has an application that waits for the debugger.
const DEBUG_APPLICATION: u32 = 0x1000;
/// The process manager sends this before it ends the processes.
const BEFORE_TERMINATION: u32 = 0x2000;

const NOTIFICATIONS: [u32; 13] = [
    TERMINATE,
    NotificationId::SLEEP_REQUESTED.0,
    NotificationId::SLEEP_DENIED.0,
    NotificationId::SLEEP_ALLOWED.0,
    NotificationId::GOING_TO_SLEEP.0,
    NotificationId::FULLY_WAKING_UP.0,
    NotificationId::FULLY_AWAKE.0,
    NotificationId::HALF_AWAKE.0,
    SHELL_OPENED,
    SHELL_CLOSED,
    DEBUG_APPLICATION,
    BEFORE_TERMINATION,
    luma_plugin::EVENT,
];

pub fn main() {
    let system = system::start();
    luma_cheats::menu::seed(svc::system_tick());
    settings::load();
    filters::load();
    luma_plugin::start();

    menu::start(Main {
        root: &MENU,
        each_round: luma_cheats::menu::apply,
    });
    tasks::start();
    error_display::start();

    require(services::serve(
        &system.srv,
        &[luma_plugin::SERVICE],
        &NOTIFICATIONS,
        &mut [],
        &mut Rosalina,
    ));
    tasks::stop();
    menu::join();
    error_display::join();
}

struct Rosalina;

impl Handler for Rosalina {
    fn request(&mut self, message: Message<'_>) {
        luma_plugin::handle_request(message.words);
    }

    fn notification(&mut self, id: u32) {
        match id {
            TERMINATE => {}
            // The first one also arrives when the system starts.
            SHELL_OPENED | SHELL_CLOSED => {
                let is_closed = id == SHELL_CLOSED;
                sleep::set_closed(is_closed);
                luma_plugin::notify_shell(is_closed);
                if !is_closed {
                    settings::restore();
                }
                system::set_should_close(is_closed);
            }
            DEBUG_APPLICATION => tasks::run(luma_gdb::attach_next_application),
            BEFORE_TERMINATION => {
                network::release_connection(true);
                let _ = input_redirection::stop(100_000_000);
                luma_gdb::terminate();
                system_config::disconnect();
                input::stop();
                new_3ds::stop();
                system::terminate();
            }
            luma_plugin::EVENT => luma_plugin::handle_event(),
            _ => handle_sleep(NotificationId(id)),
        }
    }
}

#[doc(alias = "handleSleepNotification")]
// Its requests to services must not take stack from everything else that this thread does.
#[inline(never)]
fn handle_sleep(id: NotificationId) {
    let ptm = PtmSysm::open(&system::get().srv);
    match id {
        NotificationId::SLEEP_REQUESTED => {
            system::set_should_close(true);
            // Connections do not survive it.
            let _ = ptm.and_then(|ptm| ptm.reply_to_sleep_query(network::is_active()));
        }
        NotificationId::SLEEP_DENIED | NotificationId::FULLY_AWAKE => {
            system::set_should_close(false);
        }
        _ => {
            let _ = ptm.and_then(|ptm| ptm.notify_sleep_preparation_complete(id.ack_value()));
        }
    }
}
