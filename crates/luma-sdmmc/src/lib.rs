// SPDX-License-Identifier: MPL-2.0 OR GPL-2.0-or-later
// Copyright (c) 2014-2015, Normmatt
//! The SD card and the NAND of the 3DS, both behind one controller that the ARM9 drives.
//!
//! [`Sdmmc::start`] sets up the controller and both devices. After that, sectors move word by word
//! through the FIFO of the controller, without DMA and without interrupts.
//!
//! A wrong write to the NAND leaves a console that does not start. So there is no function that
//! writes to any sector of it. [`Sdmmc::write_ctr_partition`] takes a [`CtrPartition`], which only
//! the driver makes, from the partition table on the NAND itself.
#![no_std]

mod driver;
#[cfg(feature = "model")]
pub mod model;
mod partition;
mod registers;

pub use driver::{Error, Result, Sdmmc};
pub use partition::{CtrPartition, find_ctr_partition};
pub use registers::{Hardware, Register, Registers};

pub const SECTOR_SIZE: usize = 512;
pub type Sector = [u8; SECTOR_SIZE];
