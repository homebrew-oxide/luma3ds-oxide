// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! The driver against a model of the controller with both devices.

use luma_sdmmc::model::{NAND, NAND_SECTORS, SD, SdmmcModel as Model, nand_specific_data};
use luma_sdmmc::{Error, Register, Sdmmc, Sector, find_ctr_partition};

fn header(partitions: &[(u8, u32, u32)]) -> Sector {
    let mut header = [0; 512];
    header[0x100..0x104].copy_from_slice(b"NCSD");
    for (index, &(kind, first, size)) in partitions.iter().enumerate() {
        header[0x110 + index] = kind;
        header[0x120 + index * 8..][..4].copy_from_slice(&first.to_le_bytes());
        header[0x124 + index * 8..][..4].copy_from_slice(&size.to_le_bytes());
    }
    header
}

/// A table with the order of a real one.
fn usual_header() -> Sector {
    header(&[
        (1, 0, 0x5000),
        (4, 0x5000, 0x80),
        (3, 0x5080, 0x100),
        (3, 0x5180, 0x100),
        (1, 0x5280, 100),
    ])
}

fn started(model: Model) -> Sdmmc<Model> {
    let mut sdmmc = Sdmmc::with_registers(model);
    sdmmc.registers().commands.clear();
    sdmmc
}

fn content(seed: u8) -> Sector {
    std::array::from_fn(|index| (index as u8).wrapping_mul(7) ^ seed)
}

#[test]
fn starts_both_devices() {
    let mut sdmmc = Sdmmc::with_registers(Model::default());
    assert!(sdmmc.has_nand() && sdmmc.has_sd() && sdmmc.sd_is_writable());
    assert_eq!(sdmmc.nand_sectors(), NAND_SECTORS);
    assert_eq!(sdmmc.sd_sectors(), (0x73A7 + 1) * 1024);
    let model = sdmmc.registers();
    assert_eq!(model.power, [0, 0x200]);
    assert_eq!(model.waits, [0xF000, 1 << 22]);
    let commands = |device| {
        let of_device = model
            .commands
            .iter()
            .filter(move |command| command.0 == device);
        of_device
            .map(|command| (command.1, command.2))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        commands(NAND),
        [
            (0, 0),
            (1, 0x10_0000),
            (1, 0x10_0000),
            (1, 0x10_0000),
            (2, 0),
            (3, 0x1_0000),
            (9, 0x1_0000),
            (7, 0x1_0000),
            (6, 0x3B7_0100),
            (6, 0x3B9_0100),
            (13, 0x1_0000),
            (16, 512),
        ]
    );
    let sd = commands(SD);
    assert_eq!(sd[..2], [(0, 0), (8, 0x1AA)]);
    assert_eq!(sd[2..8], [(55, 0), (41, 0x40FF_8000)].repeat(3));
    let address = 0xB368_0000;
    let rest = [
        (2, 0),
        (3, 0),
        (9, address),
        (7, address),
        (55, address),
        (6, 2),
        (13, address),
        (16, 512),
    ];
    assert_eq!(sd[8..], rest);
}

#[test]
fn knows_the_switch_of_the_card() {
    let mut model = Model::default();
    model.writable = false;
    let mut sdmmc = started(model);
    assert!(sdmmc.has_sd() && !sdmmc.sd_is_writable());
}

#[test]
fn works_without_a_card() {
    let mut model = Model::default();
    model.devices[SD].present = false;
    let mut sdmmc = started(model);
    assert!(sdmmc.has_nand() && !sdmmc.has_sd());
    assert_eq!(sdmmc.read_sd(0, &mut [[0; 512]]), Err(Error));
    assert_eq!(sdmmc.write_sd(0, &[[0; 512]]), Err(Error));
    assert!(sdmmc.registers().commands.is_empty());
    assert_eq!(sdmmc.read_nand(0, &mut [[0; 512]]), Ok(()));
}

#[test]
fn moves_sectors() {
    for high_capacity in [true, false] {
        let mut model = Model::default();
        model.devices[SD].high_capacity = high_capacity;
        model.devices[SD].specific_data = nand_specific_data();
        model.devices[NAND].sectors.insert(9, content(9));
        let mut sdmmc = started(model);
        let data = [content(1), content(2), content(3)];
        assert_eq!(sdmmc.write_sd(1000, &data), Ok(()));
        let mut read = [[0xEE; 512]; 5];
        assert_eq!(sdmmc.read_sd(999, &mut read), Ok(()));
        assert_eq!(read, [[0; 512], data[0], data[1], data[2], [0; 512]]);
        assert_eq!(sdmmc.read_nand(9, &mut read[..1]), Ok(()));
        assert_eq!(read[0], content(9));

        let scale = if high_capacity { 1 } else { 512 };
        let commands = [
            (SD, 25, 1000 * scale),
            (SD, 18, 999 * scale),
            (NAND, 18, 9 * 512),
        ];
        assert_eq!(sdmmc.registers().commands, commands);
        assert_eq!(*sdmmc.registers().get(Register::Port) & 3, SD as u16);
    }
}

#[test]
fn refuses_sectors_that_do_not_fit_into_commands() {
    let mut model = Model::default();
    model.devices[SD].high_capacity = false;
    model.devices[SD].specific_data = nand_specific_data();
    let mut sdmmc = started(model);
    // In bytes this position would wrap around to sector 0.
    assert_eq!(sdmmc.write_sd(1 << 23, &[content(0)]), Err(Error));
    assert_eq!(sdmmc.read_nand(1 << 23, &mut [[0; 512]]), Err(Error));
    assert!(sdmmc.registers().commands.is_empty());
}

#[test]
fn reports_errors_of_devices() {
    let mut sdmmc = started(Model::default());
    sdmmc.registers().fail = Some(18);
    assert_eq!(sdmmc.read_sd(0, &mut [[0; 512]]), Err(Error));
    assert_eq!(sdmmc.read_nand(0, &mut [[0; 512]]), Err(Error));
    assert_eq!(sdmmc.ctr_partition(), Err(Error));
    for command in [2, 3, 9, 7, 6, 13, 16] {
        let mut model = Model::default();
        model.fail = Some(command);
        let sdmmc = Sdmmc::with_registers(model);
        assert!(!sdmmc.has_nand() && !sdmmc.has_sd(), "command {command}");
    }
}

#[test]
fn identifies_the_nand() {
    let mut sdmmc = started(Model::default());
    let expected = Ok(std::array::from_fn(|index| index as u8 + 1));
    assert_eq!(sdmmc.nand_identification(), expected);
    assert_eq!(
        sdmmc.read_nand(0, &mut [[0; 512]]),
        Ok(()),
        "it is selected again"
    );
    sdmmc.registers().fail = Some(10);
    assert_eq!(sdmmc.nand_identification(), Err(Error));
}

#[test]
fn writes_only_inside_the_partition() {
    let mut model = Model::default();
    model.devices[NAND].sectors.insert(0, usual_header());
    let mut sdmmc = started(model);
    let partition = sdmmc.ctr_partition().unwrap();
    assert_eq!(partition.sectors(), 0x5280..0x5280 + 100);

    let data = [content(4), content(5)];
    assert_eq!(sdmmc.write_ctr_partition(&partition, 0, &data[..1]), Ok(()));
    assert_eq!(sdmmc.write_ctr_partition(&partition, 98, &data), Ok(()));
    sdmmc.registers().commands.clear();
    for first in [
        99,
        100,
        0x5280,
        u32::MAX - 0x5280 + 1,
        u32::MAX - 1,
        u32::MAX,
    ] {
        assert_eq!(
            sdmmc.write_ctr_partition(&partition, first, &data),
            Err(Error)
        );
    }
    let model = sdmmc.registers();
    assert!(model.commands.is_empty());
    let written: Vec<_> = model.devices[NAND].sectors.keys().copied().collect();
    assert_eq!(written, [0, 0x5280, 0x5280 + 98, 0x5280 + 99]);
}

#[test]
fn finds_the_partition() {
    assert_eq!(find_ctr_partition(&usual_header()), Some(0x5280..0x52E4));
    let mut other = usual_header();
    other[0x100] = 0;
    assert_eq!(find_ctr_partition(&other), None);
    for (partitions, expected) in [
        (&[(1, 1, 1)][..], None),
        (&[(1, 1, 1), (3, 2, 2)], None),
        (&[(1, 1, 1), (1, 7, 2)], Some(7..9)),
        (&[(1, 1, 1), (1, 0, 2)], None),
        (&[(1, 1, 1), (1, 5, 0)], None),
        (&[(1, 1, 1), (1, u32::MAX, 2)], None),
        (
            &[
                (0, 0, 0),
                (0, 0, 0),
                (0, 0, 0),
                (0, 0, 0),
                (0, 0, 0),
                (0, 0, 0),
                (0, 0, 0),
                (1, 3, 4),
            ],
            Some(3..7),
        ),
    ] {
        assert_eq!(find_ctr_partition(&header(partitions)), expected);
    }
}
