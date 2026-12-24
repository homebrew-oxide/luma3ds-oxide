// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2022 Aurora Wright, TuxSH
//! Pages about the console and Luma3DS.

use ctru_services::fs::SdMmcSpeedInfo;
use ctru_sys::os::{self, SYSCLOCK_SDMMC};
use ctru_sys::{RawHandle, Result};
use luma_abi::svc::SystemInfo;

use crate::canvas::{Canvas, Color, SPACING_Y};
use crate::format::Text;
use crate::memory::MemoryMap;
use crate::menu::Item;
use crate::overlay::Overlay;
use crate::{status, system};

pub const SYSTEM_ITEM: Item = Item::run("System info", |overlay| {
    let version = os::kernel_version();
    let console = status::console();
    overlay.show(|canvas| draw_system_info(canvas, version, &console));
});
pub const CREDITS_ITEM: Item = Item::run("Credits", |overlay| overlay.show(draw_credits));
/// Not in releases.
#[doc(alias = "rosalinaMenuShouldShowDebugInfo")]
pub const DEBUG_ITEM: Item = Item::run("Debug info", show_debug_info)
    .visible_if(|| system::info(SystemInfo::IS_RELEASE) == 0);

#[doc(alias = "RosalinaMenu_ShowSystemInfo")]
fn draw_system_info(canvas: &mut Canvas, kernel: os::SystemVersion, console: &status::Console) {
    canvas.print(10, 10, Color::TITLE, "Rosalina -- System info");
    let mut y = 30;
    if let Some([top, bottom]) = console.screen_types {
        let text = format_args!(
            "Top screen type:    {top}\n\
             Bottom screen type: {bottom}\n\n"
        );
        y = canvas.print(10, y, Color::WHITE, text);
    }
    let (major, minor, revision) = (kernel.major(), kernel.minor(), kernel.revision());
    let text = format_args!("Kernel version:     {major}.{minor}-{revision}\n\n");
    y = canvas.print(10, y, Color::WHITE, text);
    if let (Some((major, minor)), Some(info)) = (console.mcu_version, console.mcu_info) {
        let (pmic, battery) = (info[1], info[2]);
        let text = format_args!(
            "MCU FW version:     {major}.{minor}\n\
             PMIC vendor:        {pmic}\n\
             Battery vendor:     {battery}\n\n"
        );
        canvas.print(10, y, Color::WHITE, text);
    }
}

#[doc(alias = "RosalinaMenu_ShowCredits")]
fn draw_credits(canvas: &mut Canvas) {
    canvas.print(10, 10, Color::TITLE, "Rosalina -- Luma3DS credits");
    let mut y = canvas.print(10, 30, Color::WHITE, "Luma3DS (c) 2016-2026 LumaTeam") + SPACING_Y;
    for line in [
        "3DSX loading code by fincs",
        "Networking code & basic GDB functionality by Stary",
        "InputRedirection by Stary (PoC by ShinyQuagsire)",
    ] {
        y = canvas.print(10, y + SPACING_Y, Color::WHITE, line);
    }
    let thanks = "Special thanks to:\n  \
                  fincs, WinterMute, mtheall, piepie62,\n  \
                  Luma3DS contributors, libctru contributors,\n  \
                  other people";
    canvas.print(10, y + 2 * SPACING_Y, Color::WHITE, thanks);
}

#[doc(alias = "RosalinaMenu_ShowDebugInfo")]
fn show_debug_info(overlay: &Overlay) {
    let memory = Text::<511>::new(MemoryMap {
        process: RawHandle::CURRENT_PROCESS,
        size: 511,
    });
    let extension = system::info(SystemInfo::KERNEL_EXTENSION) as u64;
    let start = (extension >> 32) as u32;
    let end = start.wrapping_add(extension as u32);
    let fs = &system::get().fs;
    overlay.show(|canvas| {
        canvas.print(10, 10, Color::TITLE, "Rosalina -- Debug info");
        let mut y = canvas.print(10, 30, Color::WHITE, memory.as_str());
        let text = format_args!("Kernel ext PA: {start:08x} - {end:08x}\n\n");
        y = canvas.print(10, y, Color::WHITE, text);
        for (name, info) in [
            ("SDMC", fs.sdmc_speed_info()),
            ("NAND", fs.nand_speed_info()),
        ] {
            y = draw_speed(canvas, y, name, info);
        }
        let kind = os::application_memory_type();
        canvas.print(10, y, Color::WHITE, format_args!("APPMEMTYPE: {kind}\n"));
    });
}

fn draw_speed(canvas: &mut Canvas, y: u32, name: &str, info: Result<SdMmcSpeedInfo>) -> u32 {
    let Ok(info) = info else {
        return y;
    };
    let shift = 1 + u32::from(info.sd_clk_ctrl & 0xFF);
    let divider = 1000u32.checked_shl(shift).unwrap_or(0);
    let clock = SYSCLOCK_SDMMC.checked_div(divider).unwrap_or(0);
    let is_fast = info.high_speed_mode_enabled.0;
    let text = format_args!("{name} speed: HS={is_fast} {clock}kHz\n");
    canvas.print(10, y, Color::WHITE, text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::assert_page;

    #[test]
    fn pages_look_like_the_original() {
        let console = status::Console {
            mcu_version: Some((3, 9)),
            mcu_info: Some([0, 3, 7, 0, 0, 0, 0, 0, 0, 2]),
            screen_types: Some(["IPS", "TN"]),
        };
        let kernel = os::SystemVersion::new(2, 58, 0);
        assert_page("system_info", |overlay| {
            overlay.show(|canvas| draw_system_info(canvas, kernel, &console));
        });
        assert_page("credits", |overlay| overlay.show(draw_credits));
    }
}
