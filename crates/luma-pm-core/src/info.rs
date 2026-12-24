// SPDX-License-Identifier: MIT
// Copyright (c) 2016-2020 TuxSH
//! Registering programs and reading their extended headers.

use bytemuck::Zeroable;
use ctru_services::exheader;
use ctru_services::fs::{MediaType, ProgramInfo};

use crate::process::Slot;
use crate::{Manager, Result, System, load};

const N3DS_TITLE_MASK: u64 = 0xF000_0000;
const N3DS_TITLE_BIT: u64 = 0x2000_0000;
const MAX_DEPENDENCIES: usize = 48;

pub(crate) const REBOOTING: ctru_sys::ResultCode = ctru_sys::ResultCode(0xC8A0_5801_u32 as i32);
/// Not found: there is no running application.
pub(crate) const NO_APPLICATION: ctru_sys::ResultCode =
    ctru_sys::ResultCode(0xD080_5900_u32 as i32);

pub(crate) fn without_n3ds_bits(title_id: u64) -> u64 {
    title_id & !N3DS_TITLE_MASK
}

/// On the New 3DS the version of a title for that console wins over the common one.
#[doc(alias = "registerProgram")]
pub(crate) fn register(
    system: &impl System,
    program: &ProgramInfo,
    update: &ProgramInfo,
) -> Result<u64> {
    // Titles of a computer that hosts them have no version for the New 3DS.
    if !system.console().is_new_3ds() || program.program_id >> 48 == 0xFFFF {
        return system.register_program(program, update);
    }
    let (mut program, mut update) = (*program, *update);
    program.program_id = without_n3ds_bits(program.program_id) | N3DS_TITLE_BIT;
    update.program_id = without_n3ds_bits(update.program_id) | N3DS_TITLE_BIT;
    system.register_program(&program, &update).or_else(|_| {
        program.program_id = without_n3ds_bits(program.program_id);
        update.program_id = without_n3ds_bits(update.program_id);
        system.register_program(&program, &update)
    })
}

/// The titles that a program needs, without the bits for the New 3DS.
#[derive(Debug)]
pub(crate) struct Dependencies {
    titles: [u64; MAX_DEPENDENCIES],
    len: usize,
}

impl Dependencies {
    pub const fn new() -> Self {
        Self {
            titles: [0; MAX_DEPENDENCIES],
            len: 0,
        }
    }

    pub fn titles(&self) -> &[u64] {
        &self.titles[..self.len]
    }

    fn push(&mut self, title: u64) {
        self.titles[self.len] = title;
        self.len += 1;
    }

    /// The Old 3DS leaves out titles that exist for the New 3DS only.
    #[doc(alias = "listDependencies")]
    pub fn read(system: &impl System, exheader: &exheader::Info) -> Self {
        let new = system.console().is_new_3ds();
        let mut dependencies = Self::new();
        for &title in exheader
            .sci
            .dependencies
            .iter()
            .take_while(|&&title| title != 0)
        {
            if new || title & N3DS_TITLE_MASK == 0 {
                dependencies.push(without_n3ds_bits(title));
            }
        }
        dependencies
    }

    #[doc(alias = "getAndListDependencies")]
    pub fn of(system: &impl System, program: u64, exheader: &mut exheader::Info) -> Result<Self> {
        system.program_info(program, exheader)?;
        Ok(Self::read(system, exheader))
    }
}

/// Every title that a program needs, directly or not, while it is being launched.
#[derive(Debug)]
pub(crate) struct DependencyTree {
    pub titles: Dependencies,
    /// The process of each title that runs.
    pub processes: [Option<Slot>; MAX_DEPENDENCIES],
    /// How often each title without a process is needed.
    pub references: [u16; MAX_DEPENDENCIES],
}

impl DependencyTree {
    pub const fn new() -> Self {
        Self {
            titles: Dependencies::new(),
            processes: [None; MAX_DEPENDENCIES],
            references: [0; MAX_DEPENDENCIES],
        }
    }

    /// Adds what one more program needs, and counts it for the processes that run already.
    #[doc(alias = "listMergeUniqueDependencies")]
    pub fn merge(&mut self, system: &impl System, exheader: &exheader::Info) {
        let added = Dependencies::read(system, exheader);
        let mut references = [0_u16; MAX_DEPENDENCIES];

        let processes = system.processes();
        for &title in added.titles() {
            match self
                .titles
                .titles()
                .iter()
                .position(|&known| known == title)
            {
                Some(i) => references[i] += 1,
                None => {
                    let i = self.titles.len;
                    assert!(i < MAX_DEPENDENCIES, "too many dependencies");
                    self.titles.push(title);
                    references[i] = 1;
                    self.processes[i] =
                        processes.borrow().find_by_title(title).map(|id| id as Slot);
                }
            }
        }

        for (i, &count) in references.iter().enumerate().take(self.titles.len) {
            match self.processes[i] {
                Some(id) => processes
                    .borrow_mut()
                    .get_mut(id.into())
                    .add_references(count.into()),
                None => self.references[i] += count,
            }
        }
    }
}

/// The core information and the system flags of a title that need not run.
#[doc(alias = "GetTitleExHeaderFlags")]
pub(crate) fn exheader_flags(
    system: &impl System,
    manager: &Manager,
    program: &ProgramInfo,
) -> Result<(exheader::Arm11CoreInfo, exheader::SystemInfoFlags)> {
    if load(&manager.preparing_for_reboot) {
        return Err(REBOOTING);
    }
    let mut exheader = system.exheader();
    let handle = register(system, program, program)?;
    let result = system.program_info(handle, &mut exheader);
    let _ = system.unregister_program(handle);
    result.map(|()| {
        (
            exheader.aci.local_caps.core_info,
            exheader.sci.codeset_info.flags,
        )
    })
}

/// The title, process and launch flags of the running application.
#[doc(alias = "GetCurrentAppInfo")]
pub(crate) fn current_application(system: &impl System) -> Result<(ProgramInfo, u32, u32)> {
    let processes = system.processes();
    let list = processes.borrow();
    let id = list.running_application.ok_or(NO_APPLICATION)?;
    let application = list.get(id);
    let program = ProgramInfo {
        program_id: application.title_id,
        media_type: application.media_type,
        ..ProgramInfo::zeroed()
    };
    Ok((program, application.pid, application.launch_flags))
}

pub(crate) const fn nand_title(title_id: u64) -> ProgramInfo {
    ProgramInfo {
        program_id: title_id,
        media_type: MediaType::NAND,
        padding: [0; 7],
    }
}
