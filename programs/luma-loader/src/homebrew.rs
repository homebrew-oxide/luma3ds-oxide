// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2022 Aurora Wright, TuxSH, fincs

use ctru_services::exheader::Info;
use ctru_services::fs::{ArchiveId, Path};
use ctru_sys::svc::{self, CodeSetHeader};
use ctru_sys::{Handle, ResultCode};
use luma_abi::svc::{New3dsInfo, system_info_type};
use luma_module::{fail, require};
use luma_patcher::PAGE_SIZE;
use luma_patcher::homebrew::{Environment, Executable, Launcher, RelocationBuffer};

use crate::files::Files;
use crate::memory::ProgramMemory;

/// Loads the next program of the homebrew launcher in the place of the title with this `info`.
#[doc(alias = "hbldrLoadProcess")]
#[inline(never)]
pub fn load(
    info: &Info,
    files: &Files,
    launcher: &mut Launcher,
    relocations: &mut RelocationBuffer,
) -> Handle {
    let file = launcher.open_target(|path| {
        let path = Path::utf16(path)?;
        files.open_path(ArchiveId::SDMC, Path::EMPTY, path).ok()
    });
    let Some(file) = file else { fail() };
    let Some(executable) = Executable::open(&file) else {
        fail()
    };

    let mut memory = ProgramMemory::allocate(info, executable.size() / PAGE_SIZE);
    let sections = &info.sci.codeset_info;
    let base = sections.text.address;
    let environment = Environment {
        arguments: launcher.arguments(),
        is_new_3ds: is_new_3ds(),
    };
    let image = memory.image();
    if executable
        .load(&file, image, base, environment, relocations)
        .is_none()
    {
        fail()
    }
    drop(file);

    let [text, rodata, data] = executable.segment_pages();
    let rodata_address = base.wrapping_add(text * PAGE_SIZE);
    let header = CodeSetHeader {
        name: sections.name,
        text_address: base,
        text_size: text,
        text_size_total: text,
        rodata_address,
        rodata_size: rodata,
        rodata_size_total: rodata,
        data_address: rodata_address.wrapping_add(rodata * PAGE_SIZE),
        data_size: data,
        data_size_total: data,
        program_id: info.aci.local_caps.title_id,
        ..CodeSetHeader::default()
    };
    let capabilities = &info.aci.kernel_caps.descriptors;
    require(memory.into_process(&header, capabilities)).0
}

fn is_new_3ds() -> bool {
    let kind = New3dsInfo::ClockRate as i32;
    svc::system_info_with_code(system_info_type::NEW_3DS, kind).0 == ResultCode(0)
}
