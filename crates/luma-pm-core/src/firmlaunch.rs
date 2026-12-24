// SPDX-License-Identifier: MIT
// Copyright (c) 2016-2020 TuxSH
//! Starting another firmware, and the parameters that it is handed.

use crate::termination;
use crate::{Manager, Result, System, require};

/// Where the reserved configuration of Luma3DS sits in the parameters.
const RESERVED_AT: usize = 0x540;
const RESERVED_SIZE: usize = 0x74;
/// Offset and size of its data.
const DATA_AT: usize = 0x10;
const DATA_SIZE: usize = 100;

/// Blocks of the configuration savegame and where they go in the data.
const SLIDERS: (u32, usize, usize) = (0x12_0000, 0x00, 0x08);
const STEREO_DISPLAY: (u32, usize, usize) = (0x05_0005, 0x08, 0x20);
const QTM_STATUS: (u32, usize, usize) = (0x18_0000, 0x40, 0x04);
const QTM_CALIBRATION: (u32, usize, usize) = (0x18_0001, 0x28, 0x18);
const GYROSCOPE: (u32, usize, usize) = (0x04_0002, 0x44, 0x12);
const ACCELEROMETER: (u32, usize, usize) = (0x04_0003, 0x56, 0x0C);

fn crc32(data: &[u8]) -> u32 {
    !data.iter().fold(u32::MAX, |crc, &byte| {
        (0..8).fold(crc ^ u32::from(byte), |crc, _| {
            (crc >> 1) ^ (0xEDB8_8320 & (crc & 1).wrapping_neg())
        })
    })
}

/// The calibration data that the next firmware cannot read by itself.
#[doc(alias = "injectLumaReservedFirmlaunchParams")]
fn reserved_configuration(system: &impl System) -> [u8; RESERVED_SIZE] {
    let mut reserved = [0; RESERVED_SIZE];
    reserved[..4].copy_from_slice(b"LUMA");
    reserved[4] = 1;

    let config = require(system.open_config());
    let data = &mut reserved[DATA_AT..DATA_AT + DATA_SIZE];
    let mut read = |(block, at, size): (u32, usize, usize)| {
        require(system.read_config(&config, block, &mut data[at..at + size]));
    };
    read(SLIDERS);
    read(STEREO_DISPLAY);
    if system.console().is_new_3ds() {
        read(QTM_STATUS);
        read(QTM_CALIBRATION);
    }
    read(GYROSCOPE);
    read(ACCELEROMETER);
    drop(config);

    let crc = crc32(data);
    reserved[8..12].copy_from_slice(&crc.to_le_bytes());
    reserved
}

#[doc(alias = "SetFirmlaunchParams")]
pub(crate) fn set_parameters(system: &impl System, address: u32, size: usize) {
    let size = size.min(0x1000);
    system.with_parameters(|parameters| {
        if size > 0 {
            system.copy_from_client(address, &mut parameters[..size]);
        }
        parameters[size..].fill(0);
    });
    let reserved = reserved_configuration(system);
    system.with_parameters(|parameters| {
        parameters[RESERVED_AT..RESERVED_AT + RESERVED_SIZE].copy_from_slice(&reserved);
    });
}

#[doc(alias = "GetFirmlaunchParams")]
pub(crate) fn parameters(system: &impl System, address: u32, size: usize) {
    let size = size.min(0x1000);
    if size > 0 {
        system.with_parameters(|parameters| system.copy_to_client(address, &parameters[..size]));
    }
}

#[doc(alias = "LaunchFirmAsync")]
pub(crate) fn launch(system: &impl System, manager: &Manager, title_low: u32) {
    termination::terminate_for_firmware(system, manager);
    let mut title = u64::from(title_low);
    if system.console().is_new_3ds() {
        title = crate::info::without_n3ds_bits(title) | 0x2000_0000;
    }
    require(system.kernel_set_state(0, [0, title as u32, (title >> 32) as u32]));
}

#[doc(alias = "LaunchFirm")]
pub(crate) fn request(
    system: &impl System,
    manager: &Manager,
    title_low: u32,
    address: u32,
    size: usize,
) -> Result {
    set_parameters(system, address, size);
    system.run_task(manager, crate::Task::LaunchFirmware { title_low });
    Ok(())
}
