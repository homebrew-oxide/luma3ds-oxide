// SPDX-License-Identifier: LicenseRef-FatFs
// Copyright (C) 2022, ChaN, all right reserved.
//! File systems on volumes in memory.

use luma_fat::{DiskError, Disks, Drive, Error, FileSystem, OpenFlags, Sector, Timestamp};

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Fat12,
    Fat16,
    Fat32,
}

#[derive(Clone, Copy, Debug)]
struct Layout {
    kind: Kind,
    partition: u32,
    clusters: u32,
    cluster_size: u32,
}

const RESERVED: u32 = 4;
const ROOT_SECTORS: u32 = 2;

impl Layout {
    fn fat_sectors(self) -> u32 {
        let entries = self.clusters + 2;
        let bytes = match self.kind {
            Kind::Fat12 => (entries * 3).div_ceil(2),
            Kind::Fat16 => entries * 2,
            Kind::Fat32 => entries * 4,
        };
        bytes.div_ceil(512)
    }

    fn fat(self) -> u32 {
        self.partition + RESERVED
    }

    fn root(self) -> u32 {
        self.fat() + 2 * self.fat_sectors()
    }

    /// First sector of a cluster.
    fn cluster(self, cluster: u32) -> u32 {
        let root = if self.kind == Kind::Fat32 {
            0
        } else {
            ROOT_SECTORS
        };
        self.root() + root + (cluster - 2) * self.cluster_size
    }

    fn end(self) -> u32 {
        self.cluster(self.clusters + 2)
    }

    fn format(self) -> Vec<Sector> {
        let mut disk = vec![[0; 512]; self.end() as usize];
        let total = self.end() - self.partition;
        if self.partition != 0 {
            let entry = &mut disk[0][446..462];
            entry[4] = 6;
            entry[8..12].copy_from_slice(&self.partition.to_le_bytes());
            entry[12..].copy_from_slice(&total.to_le_bytes());
            disk[0][510..].copy_from_slice(&[0x55, 0xAA]);
        }
        let boot = &mut disk[self.partition as usize];
        boot[..3].copy_from_slice(&[0xEB, 0x3C, 0x90]);
        boot[11..13].copy_from_slice(&512u16.to_le_bytes());
        boot[13] = self.cluster_size as u8;
        boot[14] = RESERVED as u8;
        boot[16] = 2;
        boot[21] = 0xF8;
        match u16::try_from(total) {
            Ok(total) => boot[19..21].copy_from_slice(&total.to_le_bytes()),
            Err(_) => boot[32..36].copy_from_slice(&total.to_le_bytes()),
        }
        if self.kind == Kind::Fat32 {
            boot[36..40].copy_from_slice(&self.fat_sectors().to_le_bytes());
            boot[44] = 2;
            boot[82..90].copy_from_slice(b"FAT32   ");
        } else {
            boot[17] = (ROOT_SECTORS * 16) as u8;
            boot[22..24].copy_from_slice(&(self.fat_sectors() as u16).to_le_bytes());
            boot[54..62].copy_from_slice(b"FAT     ");
        }
        boot[510..].copy_from_slice(&[0x55, 0xAA]);
        let start: &[u8] = match self.kind {
            Kind::Fat12 => &[0xF8, 0xFF, 0xFF],
            Kind::Fat16 => &[0xF8, 0xFF, 0xFF, 0xFF],
            Kind::Fat32 => &[
                0xF8, 0xFF, 0xFF, 0xF, 0xFF, 0xFF, 0xFF, 0xF, 0xFF, 0xFF, 0xFF, 0xF,
            ],
        };
        for copy in 0..2 {
            let fat = self.fat() + copy * self.fat_sectors();
            disk[fat as usize][..start.len()].copy_from_slice(start);
        }
        disk
    }
}

/// The same volume on both drives, with a list of written sectors.
struct Memory {
    disks: [Vec<Sector>; 2],
    written: Vec<(Drive, u32)>,
    fail_writes: bool,
}

impl Disks for Memory {
    fn initialize(&mut self, _: Drive) -> Result<(), DiskError> {
        Ok(())
    }

    fn read(&mut self, drive: Drive, first: u32, sectors: &mut [Sector]) -> Result<(), DiskError> {
        let first = first as usize;
        let from = self.disks[drive as usize].get(first..first + sectors.len());
        sectors.copy_from_slice(from.ok_or(DiskError)?);
        Ok(())
    }

    fn write(&mut self, drive: Drive, first: u32, sectors: &[Sector]) -> Result<(), DiskError> {
        if self.fail_writes {
            return Err(DiskError);
        }
        self.written
            .extend((first..).take(sectors.len()).map(|sector| (drive, sector)));
        let first = first as usize;
        let to = self.disks[drive as usize].get_mut(first..first + sectors.len());
        to.ok_or(DiskError)?.copy_from_slice(sectors);
        Ok(())
    }

    fn now(&mut self) -> Timestamp {
        Timestamp(0x5A21_6000)
    }
}

fn mounted(layout: Layout) -> FileSystem<Memory> {
    let disks = [layout.format(), layout.format()];
    let mut files = FileSystem::new(Memory {
        disks,
        written: Vec::new(),
        fail_writes: false,
    });
    for drive in Drive::ALL {
        files.mount(drive).unwrap();
    }
    files
}

fn store(files: &mut FileSystem<Memory>, path: &str, content: &[u8]) -> Result<usize, Error> {
    let mut file = files.open(path, OpenFlags::WRITE | OpenFlags::REPLACE)?;
    let written = files.write(&mut file, content);
    files.close(file)?;
    written
}

fn load(files: &mut FileSystem<Memory>, path: &str) -> Result<Vec<u8>, Error> {
    let mut file = files.open(path, OpenFlags::READ)?;
    let mut content = vec![0; file.size() as usize];
    assert_eq!(files.read(&mut file, &mut content)?, content.len());
    Ok(content)
}

fn content(length: usize) -> Vec<u8> {
    (0..length).map(|i| (i ^ (i >> 8)) as u8).collect()
}

/// Volumes at both ends of the numbers of clusters that decide the kind.
const LAYOUTS: [Layout; 6] = [
    Layout {
        kind: Kind::Fat12,
        partition: 0,
        clusters: 300,
        cluster_size: 1,
    },
    Layout {
        kind: Kind::Fat12,
        partition: 63,
        clusters: 4085,
        cluster_size: 2,
    },
    Layout {
        kind: Kind::Fat16,
        partition: 0,
        clusters: 4086,
        cluster_size: 4,
    },
    Layout {
        kind: Kind::Fat16,
        partition: 128,
        clusters: 65525,
        cluster_size: 1,
    },
    Layout {
        kind: Kind::Fat32,
        partition: 0,
        clusters: 65526,
        cluster_size: 1,
    },
    Layout {
        kind: Kind::Fat32,
        partition: 2048,
        clusters: 65600,
        cluster_size: 2,
    },
];

#[test]
fn puts_files_where_the_layout_says() {
    for layout in LAYOUTS {
        let mut files = mounted(layout);
        let cluster_bytes = layout.cluster_size as usize * 512;
        let data = content(cluster_bytes * 2 + 5);
        assert_eq!(
            store(&mut files, "sdmc:/BOOT.BIN", &data),
            Ok(data.len()),
            "{layout:?}"
        );

        let disk = &files.disks().disks[0];
        let first = if layout.kind == Kind::Fat32 { 3 } else { 2 };
        let entry = &disk[layout.root() as usize][..32];
        assert_eq!(&entry[..11], b"BOOT    BIN");
        assert_eq!(entry[26..28], (first as u16).to_le_bytes());
        assert_eq!(entry[28..], (data.len() as u32).to_le_bytes());
        for (sector, expected) in (layout.cluster(first)..).zip(data.as_chunks::<512>().0) {
            assert_eq!(
                &disk[sector as usize], expected,
                "{layout:?} sector {sector}"
            );
        }

        let chain: Vec<u8> = match layout.kind {
            Kind::Fat12 => vec![0xF8, 0xFF, 0xFF, 0x03, 0x40, 0x00, 0xFF, 0x0F],
            Kind::Fat16 => vec![0xF8, 0xFF, 0xFF, 0xFF, 3, 0, 4, 0, 0xFF, 0xFF],
            Kind::Fat32 => [0x0FFF_FFF8, 0x0FFF_FFFF, 0x0FFF_FFFF, 4, 5, 0x0FFF_FFFF]
                .into_iter()
                .flat_map(u32::to_le_bytes)
                .collect(),
        };
        for copy in 0..2 {
            let fat = &disk[(layout.fat() + copy * layout.fat_sectors()) as usize];
            assert_eq!(fat[..chain.len()], chain, "{layout:?} copy {copy}");
        }
        assert_eq!(
            files.disks().disks[1],
            layout.format(),
            "the other drive stays as it was"
        );
    }
}

#[test]
fn fills_a_volume_without_leaving_it() {
    for layout in LAYOUTS {
        let mut files = mounted(layout);
        let used = u64::from(layout.kind == Kind::Fat32);
        let free = (u64::from(layout.clusters) - used) * u64::from(layout.cluster_size) * 512;
        assert_eq!(files.free_space(Drive::CtrNand), Ok(free), "{layout:?}");

        let data = content(free as usize);
        let mut file = files
            .open("nand:/all", OpenFlags::WRITE | OpenFlags::CREATE_NEW)
            .unwrap();
        assert_eq!(files.write(&mut file, &data), Ok(data.len()));
        assert_eq!(files.write(&mut file, &[1]), Ok(0));
        files.close(file).unwrap();
        assert_eq!(files.free_space(Drive::CtrNand), Ok(0));
        assert_eq!(files.create_directory("nand:/more"), Err(Error::Denied));

        let range = layout.partition..layout.end();
        for &(drive, sector) in &files.disks().written {
            assert!(
                drive == Drive::CtrNand && range.contains(&sector),
                "{layout:?} {sector}"
            );
        }

        files.mount(Drive::CtrNand).unwrap();
        assert!(load(&mut files, "nand:/all").unwrap() == data);
        files.remove("nand:/all").unwrap();
        assert_eq!(files.free_space(Drive::CtrNand), Ok(free));
    }
}

#[test]
fn keeps_long_names_and_directories() {
    let mut files = mounted(LAYOUTS[2]);
    files.create_directory("sdmc:/luma").unwrap();
    files.create_directory("sdmc:/luma/payloads").unwrap();
    files.set_drive(Drive::SdCard);
    files.set_directory("/luma").unwrap();
    store(&mut files, "payloads/left_GodMode9.firm", b"left").unwrap();
    store(
        &mut files,
        "payloads/\u{e9}t\u{e9} \u{65e5}\u{672c}.firm",
        b"other",
    )
    .unwrap();

    let entry = files
        .metadata("sdmc:/LUMA/PAYLOADS/LEFT_GODMODE9.FIRM")
        .unwrap();
    assert_eq!(entry.name.as_str(), "LEFT_GODMODE9.FIRM");
    assert_eq!(entry.short_name.as_str(), "LEFT_G~1.FIR");
    assert_eq!((entry.size, entry.modified), (4, Timestamp(0x5A21_6000)));

    let (mut directory, first) = files.find_first("payloads", "*.firm").unwrap();
    assert_eq!(first.unwrap().name.as_str(), "left_GodMode9.firm");
    let second = files.find_next(&mut directory, "*.firm").unwrap().unwrap();
    assert_eq!(second.name.as_str(), "\u{e9}t\u{e9} \u{65e5}\u{672c}.firm");
    assert!(files.find_next(&mut directory, "*.firm").unwrap().is_none());

    files
        .rename("payloads/left_GodMode9.firm", "right_GodMode9.firm")
        .unwrap();
    assert_eq!(
        load(&mut files, "sdmc:/luma/right_GodMode9.firm").unwrap(),
        b"left"
    );
    assert_eq!(
        files.metadata("payloads/left_GodMode9.firm").err(),
        Some(Error::NoFile)
    );
    assert_eq!(files.remove("payloads"), Err(Error::Denied));
}

#[test]
fn reports_what_the_drive_reports() {
    let mut files = mounted(LAYOUTS[0]);
    store(&mut files, "sdmc:/file", b"before").unwrap();
    files.disks_mut().fail_writes = true;
    assert_eq!(store(&mut files, "sdmc:/file", b"after"), Err(Error::Disk));
    files.disks_mut().fail_writes = false;
    files.disks_mut().disks[1][0] = [0; 512];
    assert_eq!(files.mount(Drive::CtrNand), Err(Error::NoFileSystem));
    files.unmount(Drive::CtrNand);
    assert_eq!(load(&mut files, "nand:/file"), Err(Error::NotMounted));
}
