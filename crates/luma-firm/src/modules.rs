// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! System modules that the kernel starts itself: those of the firmware, our own and files.

use core::ops::Range;

use luma_abi::boot::FirmwareType;
use luma_config::Options;
use luma_crypto::Registers;
use luma_headers::{Cxi, ExeFsHeader, MEDIA_UNIT, Ncch};
use luma_patches::{
    TWL_FILTER_SIZE, patch_legacy_module_loading, patch_module_loading, patch_twl_filter,
};

use crate::compression::decompress;
use crate::memory::{AXI_WRAM, VRAM};
use crate::native::FIRST_WITH_EXTENSION;
use crate::{Error, Firmware, FirmwareFiles, Loader, Result, image};

/// Where our own FIRM puts our modules.
const OWN_MODULES: usize = 0x0018_0000;
const MAX_SIZE: usize = 0x8_0000;
/// Firmware for DSi and GBA titles has more room for its only module.
const MAX_LEGACY_SIZE: usize = 0x60_0000;
/// Five modules of the firmware and Rosalina.
const MAX_COUNT: usize = 6;
const FILTER_FILE: &str = "twl_upscaling_filter.bin";

#[derive(Clone, Copy, Default)]
struct Module {
    /// Padded with zero bytes.
    name: [u8; 8],
    /// From our own FIRM, and not from the firmware.
    is_own: bool,
    offset: usize,
    size: usize,
}

struct Modules {
    list: [Module; MAX_COUNT],
    count: usize,
}

impl Modules {
    fn push(&mut self, module: Module) -> Result {
        let entry = self.list.get_mut(self.count).ok_or(Error::ModuleLayout)?;
        *entry = module;
        self.count += 1;
        Ok(())
    }
}

fn read_header(data: &[u8]) -> Option<Cxi> {
    data.get(..size_of::<Cxi>())
        .map(bytemuck::pod_read_unaligned)
}

/// The module at the start of `data`.
fn parse(data: &[u8], offset: usize, is_own: bool) -> Option<Module> {
    let header = read_header(data)?;
    let size = header.ncch.content_size.checked_mul(MEDIA_UNIT)? as usize;
    (size != 0).then_some(Module {
        name: header.extended_header.system_control_info.name,
        is_own,
        offset,
        size,
    })
}

/// A module in its place.
struct Copied {
    size: usize,
    code: Range<usize>,
}

/// Copies a module to the start of `target`, and decompresses its code if `decompresses` is set.
#[doc(alias = "copyKip")]
fn copy_module(target: &mut [u8], source: &[u8], decompresses: bool) -> Result<Copied> {
    let mut header = read_header(source).ok_or(Error::ModuleLayout)?;
    let unit = 1_usize
        .checked_shl(9 + u32::from(header.ncch.flags[6]))
        .ok_or(Error::ModuleLayout)?;
    let in_bytes = |units: u32| {
        (units as usize)
            .checked_mul(unit)
            .ok_or(Error::ModuleLayout)
    };
    let size = in_bytes(header.ncch.content_size)?;
    if size > target.len() {
        return Err(Error::ModulesTooLarge);
    }
    let source = source.get(..size).ok_or(Error::ModuleLayout)?;
    target[..size].copy_from_slice(source);

    let exefs_offset = in_bytes(header.ncch.exefs_offset)?;
    let code_start = exefs_offset.saturating_add(size_of::<ExeFsHeader>());
    let exefs = target.get(exefs_offset..code_start);
    let mut exefs: ExeFsHeader = bytemuck::pod_read_unaligned(exefs.ok_or(Error::ModuleLayout)?);
    let [code, second, ..] = &mut exefs.files;
    if code.name != *b".code\0\0\0" || code.offset != 0 || second.size != 0 {
        return Err(Error::ModuleLayout);
    }
    let compressed_size = code.size as usize;

    let info = &mut header.extended_header.system_control_info;
    if !decompresses || info.flags & 1 == 0 {
        let code = code_start..code_start.saturating_add(compressed_size);
        target.get(code.clone()).ok_or(Error::ModuleLayout)?;
        return Ok(Copied { size, code });
    }

    let sizes = [info.text, info.rodata, info.data].map(|part| part.size);
    let code_size = sizes.into_iter().fold(0, u32::wrapping_add);
    let code_end = code_start.saturating_add(code_size as usize);
    let size = code_start.saturating_add((code_size as usize).next_multiple_of(unit));
    if size > target.len() {
        return Err(Error::ModulesTooLarge);
    }
    decompress(&mut target[code_start..], compressed_size).ok_or(Error::ModuleLayout)?;
    target[code_end..size].fill(0);

    code.size = code_size;
    info.flags &= !1;
    header.ncch.exefs_size = ((size - code_start) / unit) as u32;
    header.ncch.content_size = (size / unit) as u32;
    target[exefs_offset..code_start].copy_from_slice(bytemuck::bytes_of(&exefs));
    target[..size_of::<Cxi>()].copy_from_slice(bytemuck::bytes_of(&header));
    Ok(Copied {
        size,
        code: code_start..code_end,
    })
}

/// Reads the file that replaces the module with this name. Returns zero if there is none.
fn read_external(
    files: &mut impl FirmwareFiles,
    name: &[u8; 8],
    target: &mut [u8],
) -> Result<usize> {
    const FOLDER: &[u8] = b"sysmodules/";
    const EXTENSION: &[u8] = b".cxi";
    let length = name.iter().position(|&byte| byte == 0).unwrap_or(8);
    let mut path = [0; FOLDER.len() + 8 + EXTENSION.len()];
    let parts = [FOLDER, &name[..length], EXTENSION];
    let bytes = parts.into_iter().flatten();
    path.iter_mut()
        .zip(bytes)
        .for_each(|(to, from)| *to = *from);
    let path = &path[..FOLDER.len() + length + EXTENSION.len()];
    let Ok(path) = str::from_utf8(path) else {
        return Ok(0);
    };

    let size = files.size(path);
    if size == 0 {
        return Ok(0);
    }
    let target = target.get_mut(..size).ok_or(Error::ModulesTooLarge)?;
    let is_valid = size > size_of::<Cxi>() + 0x200
        && files.read(path, target) == size
        && read_header(target).is_some_and(|header| {
            header.ncch.magic == Ncch::MAGIC
                && header.extended_header.system_control_info.name == *name
        });
    if is_valid {
        Ok(size)
    } else {
        Err(Error::InvalidExternalModule)
    }
}

impl<F: FirmwareFiles, A: Registers, H: Registers> Loader<'_, F, A, H> {
    /// Collects the modules of the firmware. Our own ones replace those with the same name or go
    /// behind them.
    fn list_modules(&mut self, firmware: &Firmware) -> Result<Modules> {
        let mut modules = Modules {
            list: [Module::default(); MAX_COUNT],
            count: 0,
        };
        let section = image::section(self.memory.firm, 0);
        let mut offset = 0;
        while offset < section.len() {
            let module = parse(&section[offset..], offset, false).ok_or(Error::ModuleLayout)?;
            modules.push(module)?;
            offset += module.size;
        }

        let has_own = matches!(firmware.kind, FirmwareType::Native | FirmwareType::Safe)
            && (self.model.new_3ds || firmware.version >= FIRST_WITH_EXTENSION);
        let mut offset = OWN_MODULES;
        while has_own
            && let Some(data) = self.memory.vram.get(offset..)
            && read_header(data).is_some_and(|header| header.ncch.magic == Ncch::MAGIC)
        {
            let module = parse(data, offset, true).ok_or(Error::ModuleLayout)?;
            offset += module.size;
            let known = modules.list[..modules.count].iter_mut();
            match known
                .take(MAX_COUNT - 1)
                .find(|known| known.name == module.name)
            {
                Some(known) => *known = module,
                None => modules.push(module)?,
            }
        }
        Ok(modules)
    }

    /// Puts all modules to where the kernel starts them, and tells it how many bytes that are.
    #[doc(alias = "mergeSection0")]
    pub(crate) fn merge_modules(&mut self, firmware: &Firmware, options: Options) -> Result {
        let is_twl = firmware.kind == FirmwareType::Twl;
        let is_legacy = is_twl || firmware.kind == FirmwareType::Agb;
        let modules = self.list_modules(firmware)?;
        let target = image::header(self.memory.firm).sections[0].address;
        let section = image::section_range(self.memory.firm, 0);

        // Our own modules are in the VRAM. Only the firmware that does not use them puts its own
        // module there.
        let (target, own): (_, &[u8]) = if AXI_WRAM.contains(&target) {
            let start = (target - AXI_WRAM.start) as usize;
            (&mut self.memory.axi_wram[start..], self.memory.vram)
        } else if VRAM.contains(&target) {
            let start = (target - VRAM.start) as usize;
            (&mut self.memory.vram[start..], &[])
        } else {
            return Err(Error::ModuleLayout);
        };
        let max_size = if is_legacy { MAX_LEGACY_SIZE } else { MAX_SIZE };
        let limit = max_size.min(target.len());
        let target = &mut target[..limit];

        let mut end = 0;
        for module in &modules.list[..modules.count] {
            let target = &mut target[end..];
            if options.contains(Options::EXTERNAL_FIRMWARE_AND_MODULES) {
                let size = read_external(&mut self.files, &module.name, target)?;
                if size != 0 {
                    end += size;
                    continue;
                }
            }
            let source = if module.is_own {
                own
            } else {
                &self.memory.firm[section.clone()]
            };
            let source = source.get(module.offset..).ok_or(Error::ModuleLayout)?;
            // The filter is in the code of TwlBg, which is compressed.
            let is_twl_bg = is_twl && module.name.starts_with(b"TwlBg\0");
            let copied = copy_module(target, source, is_twl_bg)?;
            if is_twl_bg && options.contains(Options::DSI_EXTERNAL_FILTER) {
                let mut filter = [0; TWL_FILTER_SIZE];
                if self.files.read(FILTER_FILE, &mut filter) == TWL_FILTER_SIZE {
                    // The firmware works without it as well.
                    let _ = patch_twl_filter(&mut target[copied.code], &filter);
                }
            }
            end += copied.size;
        }

        let kernel = image::section(self.memory.firm, 1);
        let new_size = end as u32;
        let result = if is_legacy {
            patch_legacy_module_loading(kernel, new_size)
        } else {
            let old_size = section.len() as u32;
            patch_module_loading(kernel, old_size, new_size, modules.count as u8)
        };
        result.map_err(|_| Error::PatchModuleLoading)
    }
}

#[cfg(test)]
mod tests {
    extern crate std;

    use std::collections::HashMap;
    use std::string::String;
    use std::vec;
    use std::vec::Vec;

    use luma_arm9_hw::soc::Model;
    use luma_crypto::model::{AesModel, ShaModel};
    use luma_crypto::{Aes, Keys, Sha};
    use luma_patches::FirmVersion;

    use super::*;
    use crate::Memory;

    struct Files(HashMap<String, Vec<u8>>);

    impl FirmwareFiles for Files {
        fn size(&mut self, path: &str) -> usize {
            self.0.get(path).map_or(0, Vec::len)
        }
        fn read(&mut self, path: &str, buffer: &mut [u8]) -> usize {
            let Some(data) = self.0.get(path) else {
                return 0;
            };
            buffer[..data.len()].copy_from_slice(data);
            data.len()
        }
        fn mount_ctrnand(&mut self) -> bool {
            false
        }
        fn read_firmware(&mut self, _: FirmwareType, _: &mut [u8]) -> Option<u32> {
            None
        }
    }

    fn module(name: &str, code: &[u8]) -> Vec<u8> {
        let mut data = vec![0; 0xC00];
        data[0x100..0x104].copy_from_slice(b"NCCH");
        data[0x104] = (6 + code.len().div_ceil(0x200)) as u8;
        data[0x1A0] = 5;
        data[0x200..0x200 + name.len()].copy_from_slice(name.as_bytes());
        data[0xA00..0xA05].copy_from_slice(b".code");
        data[0xA0C..0xA10].copy_from_slice(&(code.len() as u32).to_le_bytes());
        data.extend(code);
        data.resize(data.len().next_multiple_of(0x200), 0);
        data
    }

    #[test]
    fn compressed_code() {
        // Five bytes that are not compressed, then `a`, a copy, and three literals.
        let mut code = b"plaina\x00\x20bcd\x10".to_vec();
        code.extend([15, 0, 0, 8, 2, 0, 0, 0]);
        let mut source = module("TwlBg", &code);
        source[0x20D] = 1;
        source[0x218] = 10;
        source[0x228] = 7;
        source[0x238] = 5;
        let mut target = vec![0xFF; 0x1000];

        let copied = copy_module(&mut target, &source, false).unwrap();
        assert_eq!((copied.size, copied.code), (0xE00, 0xC00..0xC14));
        assert_eq!(target[..0xE00], source);

        let copied = copy_module(&mut target, &source, true).unwrap();
        assert_eq!((copied.size, copied.code), (0xE00, 0xC00..0xC16));
        assert_eq!(target[0xC00..0xC05], *b"plain");
        assert_eq!(target[0xC0D..0xC16], *b"acdbcdbcd");
        assert_eq!(target[0xC16..0xE00], [0; 0x1EA]);
        assert_eq!((target[0x20D], target[0xA0C]), (0, 0x16));

        let mut short = vec![0; 0xDFF];
        let error = copy_module(&mut short, &source, true).err();
        assert_eq!(error, Some(Error::ModulesTooLarge));
        source[0xA08] = 1;
        let error = copy_module(&mut target, &source, true).err();
        assert_eq!(error, Some(Error::ModuleLayout));
    }

    #[test]
    fn own_modules_and_files() {
        let old = [module("sm", b"old sm"), module("fs", b"old fs")].concat();
        let sm = module("sm", b"new sm");
        let menu = module("rosalina", &[7; 0x300]);
        let file = module("fs", b"file");
        let mut vram = vec![0; 0x60_0000];
        vram[OWN_MODULES..][..sm.len()].copy_from_slice(&sm);
        vram[OWN_MODULES + sm.len()..][..menu.len()].copy_from_slice(&menu);

        let mut firm = vec![0; 0x200];
        let sections = [
            [0x200, AXI_WRAM.start, old.len() as u32, 2],
            [0x200 + old.len() as u32, 0x1FF8_0000, 0x200, 2],
        ];
        for (at, section) in [0x40, 0x70].into_iter().zip(sections) {
            firm[at..at + 0x10].copy_from_slice(bytemuck::bytes_of(&section));
        }
        firm.extend(&old);
        firm.resize(firm.len() + 0x200, 0);

        let mut files = HashMap::new();
        files.insert("sysmodules/fs.cxi".into(), file.clone());
        let mut axi_wram = vec![0; 0x8_0000];
        let mut loader = Loader {
            memory: Memory {
                firm: &mut firm,
                vram: &mut vram,
                axi_wram: &mut axi_wram,
                boot_rom: &[0; 0x1_0000],
                device_id: 0,
            },
            files: Files(files),
            aes: Aes::with_registers(AesModel::default()),
            sha: Sha::with_registers(ShaModel::default()),
            keys: &Keys::NONE,
            model: Model {
                new_3ds: false,
                developer: false,
            },
        };
        let mut firmware = Firmware {
            kind: FirmwareType::Native,
            version: FirmVersion(0x25),
            prototype: None,
        };
        // The modules are in place before the kernel turns out to have nothing to patch.
        let options = Options::EXTERNAL_FIRMWARE_AND_MODULES;
        let result = loader.merge_modules(&firmware, options);
        assert_eq!(result, Err(Error::PatchModuleLoading));
        let expected = [&sm[..], &file, &menu].concat();
        assert!(loader.memory.axi_wram.starts_with(&expected));

        // A build for work on exploits has one module of its own.
        loader.memory.vram[OWN_MODULES + sm.len()..].fill(0);
        let result = loader.merge_modules(&firmware, Options::empty());
        assert_eq!(result, Err(Error::PatchModuleLoading));
        let expected = [&sm, &old[old.len() / 2..]].concat();
        assert!(loader.memory.axi_wram.starts_with(&expected));

        // Before version 5.0, the system modules stay as they are.
        firmware.version = FirmVersion(0x24);
        let result = loader.merge_modules(&firmware, Options::empty());
        assert_eq!(result, Err(Error::PatchModuleLoading));
        assert!(loader.memory.axi_wram.starts_with(&old));

        let bad = module("other", b"file");
        loader.files.0.insert("sysmodules/fs.cxi".into(), bad);
        let result = loader.merge_modules(&firmware, options);
        assert_eq!(result, Err(Error::InvalidExternalModule));
    }
}
