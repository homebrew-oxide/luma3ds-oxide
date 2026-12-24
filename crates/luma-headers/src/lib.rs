// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2020 Aurora Wright, TuxSH
//! Headers of FIRM, NCCH, ExeFS and tickets, as far as the first stage needs them.
//!
//! All numbers are little endian unless a field says otherwise. The names of the fields and their
//! meaning come from [3dbrew](https://www.3dbrew.org/).
#![no_std]
#![forbid(unsafe_code)]

mod firm;
mod ncch;
mod ticket;

pub use firm::{Arm9Bin, CopyMethod, Firm, FirmSection};
pub use ncch::{
    CodeSetInfo, Cxi, ExHeader, ExeFsFile, ExeFsHeader, MEDIA_UNIT, Ncch, SystemControlInfo,
    SystemInfo,
};
pub use ticket::Ticket;

/// Checks size and field offsets against upstream.
macro_rules! layout {
    ($type:ty, $size:literal, { $($field:ident: $offset:literal),* $(,)? }) => {
        const _: () = {
            assert!(size_of::<$type>() == $size);
            $(assert!(core::mem::offset_of!($type, $field) == $offset);)*
        };
    };
}
use layout;
