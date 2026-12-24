// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2022 Aurora Wright, TuxSH, fincs

use ctru_services::exheader::{FsAccess, Info, ResourceLimitCategory, SystemMode};
use ctru_sys::os::SystemVersion;

/// Core version of the normal firmware, and of the one for safe mode.
const NATIVE_FIRM: u32 = 2;
const SAFE_FIRM: u32 = 3;

/// The last two do not exist before system version 9.6.
const SERVICES: [&[u8]; 34] = [
    b"APT:U",
    b"ac:u",
    b"am:net",
    b"boss:P",
    b"cam:u",
    b"cfg:nor",
    b"cfg:u",
    b"csnd:SND",
    b"dsp::DSP",
    b"fs:USER",
    b"gsp::Lcd",
    b"gsp::Gpu",
    b"hid:USER",
    b"http:C",
    b"ir:USER",
    b"ir:rst",
    b"ir:u",
    b"ldr:ro",
    b"mic:u",
    b"ndm:u",
    b"news:s",
    b"nim:s",
    b"ns:s",
    b"nwm::UDS",
    b"nwm::EXT",
    b"ptm:u",
    b"ptm:sysm",
    b"pxi:dev",
    b"qtm:u",
    b"soc:U",
    b"ssl:C",
    b"y2r:u",
    b"nfc:u",
    b"mvd:STD",
];

const NFC: u8 = 0x40;
const MVD: u8 = 0x41;
const QTM: u8 = 0x42;

/// Numbers of the modules that homebrew can need, in the order in which they have to start.
///
/// PM does not start what these modules need themselves, so everything is here.
const NATIVE_MODULES: [u8; 36] = [
    0x1B, // gpio
    0x1E, // i2c
    0x21, // pdn
    0x23, // spi
    0x1F, // mcu
    0x31, // ps
    0x17, // cfg
    0x22, // ptm
    0x80, // ns, which runs already like all before it
    0x18, // codec, which hid needs without saying so
    0x1D, // hid
    0x27, // csnd, for camera
    0x16, // camera
    QTM,  // qtm
    0x1C, // gsp
    0x1A, // dsp
    0x20, // mic
    0x33, // ir
    0x2D, // nwm
    0x2E, // socket
    0x2F, // ssl
    0x29, // http
    0x24, // ac
    0x32, // friends
    0x15, // am
    0x26, // cecd
    0x34, // boss
    0x2C, // nim
    0x2B, // ndm
    0x35, // news
    MVD,  // mvd
    NFC,  // nfc
    0x38, // act
    0x37, // ro
    0x28, // dlp
    0x2A, // mp
];

/// The modules that exist in safe mode.
const SAFE_MODULES: [u8; 22] = [
    0x1B, 0x1E, 0x21, 0x23, 0x1F, 0x31, 0x17, 0x22, 0x80, 0x18, 0x1D, 0x27, 0x1C, 0x1A, 0x33, 0x2D,
    0x2E, 0x2F, 0x29, 0x24, 0x32, 0x15,
];

/// The first one names the kernel version and gets the running one.
const KERNEL_CAPABILITIES: [u32; 18] = [
    0xFC00_0000,
    // All of the DSP memory, since anyone can load firmware for the DSP.
    0xFF81_FF00,
    0xFF81_FF80,
    // Video memory, only for reading.
    0xFF91_F000,
    0xFF91_F600,
    // All registers that the ARM11 can use.
    0xFF81_EC00,
    0xFF81_F000,
    // Application memory, access to core 2, writing to the shared page, debugging.
    0xFF00_2109,
    // Up to 0x200 handles.
    0xFE00_0200,
    // The page with CONFIG11, to take over the kernel if the extension does not run.
    0xFFE1_EC40,
    // Every supervisor call.
    0xF0FF_FFFF,
    0xF1FF_FFFF,
    0xF2FF_FFFF,
    0xF3FF_FFFF,
    0xF4FF_FFFF,
    0xF5FF_FFFF,
    0xF6FF_FFFF,
    0xF7FF_FFFF,
];

/// What the running kernel tells about itself.
#[derive(Clone, Copy, Debug)]
pub struct Kernel {
    pub version: SystemVersion,
    pub core_version: u32,
    /// Memory layout of the console, see [`ctru_sys::os::application_memory_type`].
    pub memory_type: u32,
}

/// Changes the extended header of the title that homebrew replaces, so that homebrew can use the
/// whole console. `None` for a firmware that is neither the normal one nor safe mode.
#[doc(alias = "hbldrPatchExHeaderInfo")]
pub fn patch_info(info: &mut Info, kernel: Kernel) -> Option<()> {
    let is_native = kernel.core_version == NATIVE_FIRM;
    let modules: &[u8] = match kernel.core_version {
        NATIVE_FIRM => &NATIVE_MODULES,
        SAFE_FIRM => &SAFE_MODULES,
        _ => return None,
    };
    let minor = kernel.version.minor();

    let code = &mut info.sci.codeset_info;
    code.name = *b"3dsx_app";
    code.stack_size = 0x1000;

    let dependencies = &mut info.sci.dependencies;
    dependencies.fill(0);
    for (target, &module) in dependencies.iter_mut().zip(modules) {
        let is_new_3ds_only = match module {
            MVD | QTM => true,
            // The NFC reader for the Old 3DS came with system version 9.3.
            NFC => minor < 48,
            _ => false,
        };
        *target = 0x0004_0130_0000_0000
            | u64::from(is_new_3ds_only) << 29
            | u64::from(module) << 8
            | u64::from(kernel.core_version);
    }

    let caps = &mut info.aci.local_caps;
    let core = &mut caps.core_info;
    core.core_version = kernel.core_version;
    core.flag1 = core
        .flag1
        .with_use_cpu_clockrate_804mhz(false)
        .with_enable_l2c(false);
    let (old_mode, new_mode) = match kernel.memory_type {
        old @ 0..6 => (old as u8, SystemMode::N3DS_PROD.0),
        new => (SystemMode::O3DS_PROD.0, (new - 5) as u8 & 0xF),
    };
    core.flag2 = core.flag2.with_n3ds_system_mode(new_mode);
    core.flag0 = core
        .flag0
        .with_ideal_processor(0)
        .with_affinity_mask(1)
        .with_o3ds_system_mode(old_mode);
    core.priority = 0x30;

    // Homebrew can have up to 89 percent of core 1, but has to ask for it.
    caps.reslimits = [0; 16];
    caps.reslimits[0] = 1 << 7 | 89;
    caps.reslimit_category = ResourceLimitCategory::APPLICATION;

    let storage = &mut caps.storage_info;
    storage.fs_access_info = FsAccess::from_bits_retain(!0);
    storage.flags = storage
        .flags
        .with_no_romfs(true)
        .with_use_extended_savedata_access(true);

    let service_count = if is_native && minor >= 50 { 34 } else { 32 };
    caps.service_access = [[0; 8]; 34];
    for (target, name) in caps
        .service_access
        .iter_mut()
        .zip(&SERVICES[..service_count])
    {
        target[..name.len()].copy_from_slice(name);
    }

    let descriptors = &mut info.aci.kernel_caps.descriptors;
    descriptors.fill(!0);
    descriptors[..KERNEL_CAPABILITIES.len()].copy_from_slice(&KERNEL_CAPABILITIES);
    descriptors[0] |= kernel.version.0 >> 16;
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use bytemuck::Zeroable;

    fn patched(core_version: u32, minor: u32, memory_type: u32) -> Option<Info> {
        let mut info = Info::zeroed();
        info.sci.dependencies.fill(7);
        info.aci.local_caps.title_id = 0x0004_0000_0D92_1E00;
        let kernel = Kernel {
            version: SystemVersion(2 << 24 | minor << 16),
            core_version,
            memory_type,
        };
        patch_info(&mut info, kernel).map(|()| info)
    }

    fn modes(info: &Info) -> (u8, u8) {
        let core = &info.aci.local_caps.core_info;
        (core.flag0.o3ds_system_mode(), core.flag2.n3ds_system_mode())
    }

    #[test]
    fn normal_firmware() {
        let info = patched(2, 58, 7).unwrap();
        assert_eq!(&info.sci.codeset_info.name, b"3dsx_app");
        assert_eq!(info.sci.dependencies[0], 0x0004_0130_0000_1B02);
        assert_eq!(info.sci.dependencies[13], 0x0004_0130_2000_4202);
        assert_eq!(info.sci.dependencies[31], 0x0004_0130_0000_4002);
        assert_eq!(info.sci.dependencies[35..], {
            let mut rest = [0; 13];
            rest[0] = 0x0004_0130_0000_2A02;
            rest
        });
        assert_eq!(modes(&info), (0, 2));

        let caps = &info.aci.local_caps;
        assert_eq!(caps.title_id, 0x0004_0000_0D92_1E00);
        assert_eq!(caps.reslimits[..2], [0xD9, 0]);
        assert_eq!(&caps.service_access[33], b"mvd:STD\0");
        let descriptors = &info.aci.kernel_caps.descriptors;
        assert_eq!(descriptors[0], 0xFC00_023A);
        assert_eq!(descriptors[17..19], [0xF7FF_FFFF, !0]);
    }

    #[test]
    fn older_and_safe_firmware() {
        let info = patched(2, 47, 3).unwrap();
        assert_eq!(info.sci.dependencies[31], 0x0004_0130_2000_4002);
        assert_eq!(modes(&info), (3, 1));
        assert_eq!(info.aci.local_caps.service_access[32..], [[0; 8]; 2]);

        let info = patched(3, 58, 0).unwrap();
        assert_eq!(info.sci.dependencies[21], 0x0004_0130_0000_1503);
        assert_eq!(info.sci.dependencies[22], 0);
        assert_eq!(info.aci.local_caps.service_access[32..], [[0; 8]; 2]);
        assert!(patched(1, 58, 0).is_none());
    }
}
