// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2020 Aurora Wright, TuxSH
//! Entries of the MMU tables, in the format of ARMv6 without subpages.

use bitflags::bitflags;

bitflags! {
    #[doc(alias = "MemPerm")]
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct Permissions: u32 {
        const READ = 1 << 0;
        const WRITE = 1 << 1;
        const EXECUTE = 1 << 2;
    }
}

/// Entries of a table of the first level that belong to a process.
pub const USER_ENTRIES: u32 = 1024;
/// Entries of a table of the second level.
pub const SECOND_LEVEL_ENTRIES: u32 = 256;

const SMALL_PAGE_ACCESS: u32 = 3 << 4;
const SMALL_PAGE_NO_WRITE: u32 = 1 << 9;
const SMALL_PAGE_NO_EXECUTE: u32 = 1 << 0;

/// Entry that maps memory.
#[doc(alias("L1Descriptor", "L2Descriptor"))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mapping {
    /// 1 MiB.
    Section(u32),
    /// 16 MiB.
    Supersection(u32),
    /// 64 KiB.
    LargePage(u32),
    /// 4 KiB.
    SmallPage(u32),
}

/// Entry of the first level.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FirstLevel {
    Mapping(Mapping),
    /// Physical address of a table of the second level.
    Table(u32),
}

impl FirstLevel {
    #[doc(alias = "L1Descriptor__GetType")]
    pub const fn new(entry: u32) -> Option<Self> {
        match entry & 3 {
            1 => Some(Self::Table(entry & !0x3FF)),
            2 if entry & 1 << 18 == 0 => Some(Self::Mapping(Mapping::Section(entry))),
            2 => Some(Self::Mapping(Mapping::Supersection(entry))),
            _ => None,
        }
    }
}

impl Mapping {
    /// Entry of a table of the second level.
    #[doc(alias = "L2Descriptor__GetType")]
    pub const fn second_level(entry: u32) -> Option<Self> {
        match entry & 3 {
            0 => None,
            1 => Some(Self::LargePage(entry)),
            _ => Some(Self::SmallPage(entry)),
        }
    }

    /// The entry with all rights for the kernel and for programs.
    #[doc(alias("L1MMUTable__RWXForAll", "L2MMUTable__RWXForAll"))]
    pub const fn with_all_access(self) -> u32 {
        match self {
            Self::Section(entry) => entry & !(1 << 4 | 1 << 15) | 3 << 10,
            Self::Supersection(entry) => entry & !(1 << 4) | 3 << 10,
            Self::LargePage(entry) => entry & !(1 << 15 | SMALL_PAGE_NO_WRITE) | SMALL_PAGE_ACCESS,
            Self::SmallPage(entry) => small_page_with_all_access(entry),
        }
    }

    #[doc(alias("L1MMUTable__GetPAFromVA", "L2MMUTable__GetPAFromVA"))]
    pub const fn physical_address(self, address: u32) -> u32 {
        let (entry, offset_mask) = match self {
            Self::Section(entry) => (entry, 0xF_FFFF),
            Self::Supersection(entry) => (entry, 0xFF_FFFF),
            Self::LargePage(entry) => (entry, 0xFFFF),
            Self::SmallPage(entry) => (entry, 0xFFF),
        };
        entry & !offset_mask | address & offset_mask
    }

    /// What programs can do with the memory.
    #[doc(alias("L1MMUTable__GetAddressUserPerm", "L2MMUTable__GetAddressUserPerm"))]
    pub const fn user_permissions(self) -> Permissions {
        let (access, no_write, no_execute) = match self {
            Self::Section(entry) => (entry >> 10, entry & 1 << 15, entry & 1 << 4),
            Self::Supersection(entry) => (entry >> 10, 0, entry & 1 << 4),
            Self::LargePage(entry) => (entry >> 4, entry & SMALL_PAGE_NO_WRITE, entry & 1 << 15),
            Self::SmallPage(entry) => (
                entry >> 4,
                entry & SMALL_PAGE_NO_WRITE,
                entry & SMALL_PAGE_NO_EXECUTE,
            ),
        };
        if access & 2 == 0 {
            return Permissions::empty();
        }
        let mut permissions = Permissions::READ;
        if access & 1 != 0 && no_write == 0 {
            permissions = permissions.union(Permissions::WRITE);
        }
        if no_execute == 0 {
            permissions = permissions.union(Permissions::EXECUTE);
        }
        permissions
    }
}

/// A small page, or the attributes for one, with all rights.
pub const fn small_page_with_all_access(entry: u32) -> u32 {
    entry & !(SMALL_PAGE_NO_EXECUTE | SMALL_PAGE_NO_WRITE) | SMALL_PAGE_ACCESS
}

/// Entry that maps `address`. `first_level` and `second_level` read one entry: of the table of the
/// process, and of a table given by its physical address.
pub fn find(
    address: u32,
    first_level: impl FnOnce(u32) -> u32,
    second_level: impl FnOnce(u32, u32) -> u32,
) -> Option<Mapping> {
    match FirstLevel::new(first_level(address >> 20))? {
        FirstLevel::Mapping(mapping) => Some(mapping),
        FirstLevel::Table(table) => Mapping::second_level(second_level(
            table,
            address >> 12 & (SECOND_LEVEL_ENTRIES - 1),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds() {
        assert_eq!(FirstLevel::new(0x1234_5670), None);
        assert_eq!(FirstLevel::new(0x1234_5673), None);
        assert_eq!(
            FirstLevel::new(0x1FF8_1DE1),
            Some(FirstLevel::Table(0x1FF8_1C00))
        );
        assert_eq!(
            FirstLevel::new(0x2010_0002),
            Some(FirstLevel::Mapping(Mapping::Section(0x2010_0002)))
        );
        assert_eq!(
            FirstLevel::new(0x2004_0002),
            Some(FirstLevel::Mapping(Mapping::Supersection(0x2004_0002)))
        );
        assert_eq!(Mapping::second_level(0x2000_0000), None);
        assert_eq!(Mapping::second_level(1), Some(Mapping::LargePage(1)));
        assert_eq!(Mapping::second_level(2), Some(Mapping::SmallPage(2)));
        assert_eq!(Mapping::second_level(3), Some(Mapping::SmallPage(3)));
    }

    #[test]
    fn all_access() {
        assert_eq!(Mapping::Section(0x2010_8412).with_all_access(), 0x2010_0C02);
        assert_eq!(
            Mapping::Supersection(0x2004_8012).with_all_access(),
            0x2004_8C02
        );
        assert_eq!(
            Mapping::LargePage(0x2001_8201).with_all_access(),
            0x2001_0031
        );
        assert_eq!(
            Mapping::SmallPage(0x2000_1213).with_all_access(),
            0x2000_1032
        );
        for mapping in [
            Mapping::Section(2),
            Mapping::LargePage(1),
            Mapping::SmallPage(3),
        ] {
            let entry = mapping.with_all_access();
            let all = match mapping {
                Mapping::Section(_) => Mapping::Section(entry),
                Mapping::LargePage(_) => Mapping::LargePage(entry),
                _ => Mapping::SmallPage(entry),
            };
            assert_eq!(all.user_permissions(), Permissions::all());
        }
    }

    #[test]
    fn permissions() {
        let read_execute = Permissions::READ | Permissions::EXECUTE;
        // Only the kernel, read-only for programs, everything, read-only for everyone.
        assert_eq!(
            Mapping::SmallPage(0x12).user_permissions(),
            Permissions::empty()
        );
        assert_eq!(Mapping::SmallPage(0x22).user_permissions(), read_execute);
        assert_eq!(
            Mapping::SmallPage(0x32).user_permissions(),
            Permissions::all()
        );
        assert_eq!(Mapping::SmallPage(0x232).user_permissions(), read_execute);
        assert_eq!(
            Mapping::SmallPage(0x23).user_permissions(),
            Permissions::READ
        );
        assert_eq!(
            Mapping::LargePage(0x8021).user_permissions(),
            Permissions::READ
        );
        assert_eq!(
            Mapping::Section(0x8C12).user_permissions(),
            Permissions::READ
        );
        assert_eq!(
            Mapping::Supersection(0x4_8C02).user_permissions(),
            Permissions::all()
        );
    }

    #[test]
    fn walk() {
        let first = |index| match index {
            1 => 0x2000_0401,
            2 => 0x2220_0C02,
            _ => 0,
        };
        let second = |table, index| {
            assert_eq!(table, 0x2000_0400);
            if index == 0xFF { 0x2345_6032 } else { 0 }
        };
        let physical =
            |address| find(address, first, second).map(|mapping| mapping.physical_address(address));
        assert_eq!(physical(0x001F_F123), Some(0x2345_6123));
        assert_eq!(physical(0x0020_1234), Some(0x2220_1234));
        assert_eq!(physical(0x0010_0000), None);
        assert_eq!(physical(0x0030_0000), None);
        assert_eq!(
            Mapping::Supersection(0x2504_0002).physical_address(0x0112_3456),
            0x2512_3456
        );
        assert_eq!(
            Mapping::LargePage(0x2501_0001).physical_address(0x0012_3456),
            0x2501_3456
        );
    }
}
