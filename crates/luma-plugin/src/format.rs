// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! Files with the extension `3gx`.

use core::fmt::{self, Display, Formatter};
use core::mem::offset_of;

use bitflags::bitflags;
use bytemuck::{Pod, Zeroable};
use ctru_sys::result::{description, level, module, summary};
use ctru_sys::{Result, ResultCode};
use luma_menu::format::Name;

/// Reads a plugin from storage.
pub trait Source {
    /// Fills `data` as far as the file goes. Returns how much that was.
    fn read_at(&mut self, offset: u32, data: &mut [u8]) -> Result<usize>;
}

/// Why a plugin does not start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Failure {
    pub code: ResultCode,
    pub message: Message,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Message {
    /// The user does not need to know.
    None,
    Text(&'static str),
    /// See [`Names`].
    WrongGame,
}

/// Text that ends at the first zero byte.
type ShortText = [u8; 0x40];

/// Names from the file of a plugin.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Names {
    title: ShortText,
    author: ShortText,
}

impl Names {
    pub const EMPTY: Self = Self {
        title: [0; 0x40],
        author: [0; 0x40],
    };

    pub fn read(&mut self, file: &mut impl Source, header: &Header) {
        header.info.title.read_text(file, &mut self.title);
        header.info.author.read_text(file, &mut self.author);
    }
}

/// The text for a plugin that is not for the game.
impl Display for Names {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "The plugin - {} -\nis not compatible with this game.\nContact \"{}\" for more infos.",
            Name(&self.title),
            Name(&self.author)
        )
    }
}

impl Failure {
    pub const NONE: Self = Self {
        code: ResultCode::SUCCESS,
        message: Message::None,
    };

    pub const fn new(code: ResultCode, message: &'static str) -> Self {
        Self {
            code,
            message: Message::Text(message),
        }
    }

    /// For use with `map_err`.
    pub const fn because(message: &'static str) -> impl Fn(ResultCode) -> Self {
        move |code| Self::new(code, message)
    }
}

/// Result code for something wrong with a plugin.
pub const fn invalid(description: u32) -> ResultCode {
    ResultCode::new(
        level::PERMANENT,
        summary::INVALIDARG,
        module::LDR,
        description,
    )
}

/// Result code of failures without an own one.
pub const FAILED: ResultCode = ResultCode(-1);

/// `3GX$`, both here and in the [header in memory](crate::parameters::PluginHeader).
#[doc(alias = "HeaderMagic")]
pub const MAGIC: u32 = u32::from_le_bytes(*b"3GX$");
const VERSION: [u8; 4] = *b"0003";
/// Files of this version have no size of the header and end it before [`Header::reserved_end`].
#[doc(alias = "_3GX_MAGIC_OLD_V2")]
const OLD_VERSION: [u8; 4] = *b"0002";
#[doc(alias = "_3GX_VERSION_V2_HEADER_SIZE")]
const OLD_HEADER_SIZE: usize = 0x94;

/// Start of a plugin file.
#[doc(alias = "_3gx_Header")]
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct Header {
    pub magic: u32,
    pub format: [u8; 4],
    pub version: u32,
    pub header_size: u16,
    reserved: u16,
    pub info: Info,
    pub program: Program,
    /// Low halves of the title IDs that the plugin is for. It is for all if there are none.
    pub titles: List,
    pub symbol_count: u32,
    pub symbol_offset: u32,
    pub symbol_name_offset: u32,
    /// Part of the file that the plugin gets a handle to. Without one, the offset is zero.
    #[doc(alias = "_3gx_BuiltInData")]
    pub data_offset: u32,
    pub data_size: u32,
}

#[doc(alias = "_3gx_Infos")]
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct Info {
    pub author: List,
    pub title: List,
    pub summary: List,
    pub description: List,
    pub flags: Flags,
    /// What the load function returns for an intact file.
    #[doc(alias = "exeLoadChecksum")]
    pub checksum: u32,
    #[doc(alias = "builtInLoadExeArgs")]
    pub load_arguments: [u32; 4],
    #[doc(alias = "builtInSwapSaveLoadArgs")]
    pub swap_arguments: [u32; 4],
}

/// Length and place of a part of the file.
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct List {
    pub count: u32,
    pub offset: u32,
}

#[doc(alias = "_3gx_Executable")]
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct Program {
    pub code_offset: u32,
    pub rodata_offset: u32,
    pub data_offset: u32,
    pub code_size: u32,
    pub rodata_size: u32,
    pub data_size: u32,
    pub bss_size: u32,
    /// These functions end with a `NOP`.
    pub load_function: u32,
    pub swap_save_function: u32,
    pub swap_load_function: u32,
}

const _: () = {
    assert!(size_of::<Header>() == 0x9C);
    assert!(offset_of!(Header, info) == 0x10);
    assert!(offset_of!(Header, program) == 0x58);
    assert!(offset_of!(Header, titles) == 0x80);
    assert!(offset_of!(Header, data_offset) == OLD_HEADER_SIZE);
};

bitflags! {
    /// Bits 2 and 3 are the [size of the memory](Self::memory_size), bits 4 and 5 tell where the
    /// plugin works.
    #[repr(transparent)]
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Pod, Zeroable)]
    pub struct Flags: u32 {
        #[doc(alias = "embeddedExeLoadFunc")]
        const HAS_LOAD_FUNCTION = 1 << 0;
        #[doc(alias = "embeddedSwapSaveLoadFunc")]
        const HAS_SWAP_FUNCTIONS = 1 << 1;
        /// The plugin uses the words for events for something else.
        const EVENTS_SELF_MANAGED = 1 << 6;
        const SWAP_NOT_NEEDED = 1 << 7;
        #[doc(alias = "usePrivateMemory")]
        const PRIVATE_MEMORY = 1 << 8;
        #[doc(alias = "allowHomebrewLoad")]
        const ALLOW_HOMEBREW = 1 << 9;
        const _ = !0;
    }
}

impl Flags {
    #[doc(alias = "PLG_COMPAT_EMULATOR")]
    const ONLY_EMULATOR: u32 = 1;

    /// Bytes that the plugin gets for itself and its heap.
    pub const fn memory_size(self) -> u32 {
        const MIB: u32 = 1 << 20;
        // The last one is reserved.
        [5 * MIB, 2 * MIB, 10 * MIB, 5 * MIB][(self.bits() >> 2 & 3) as usize]
    }

    const fn is_only_for_emulators(self) -> bool {
        self.bits() >> 4 & 3 == Self::ONLY_EMULATOR
    }
}

impl Program {
    /// Size of what the file has of the program, all in one piece.
    pub const fn file_size(&self) -> u32 {
        self.code_size
            .wrapping_add(self.rodata_size)
            .wrapping_add(self.data_size)
    }

    /// Size of the program in memory with the [`PluginHeader`](crate::parameters::PluginHeader) in
    /// front, in whole pages.
    pub const fn memory_size(&self) -> u64 {
        let size = 0x100
            + self.code_size as u64
            + self.rodata_size as u64
            + self.data_size as u64
            + self.bss_size as u64;
        (size + 0x1000) & !0xFFF
    }
}

impl Header {
    /// Reads the header and checks whether the plugin is one for this loader.
    #[doc(alias("Check_3gx_Magic", "Read_3gx_Header"))]
    pub fn read(file: &mut impl Source) -> core::result::Result<Self, Failure> {
        let size = header_size(file)?;
        let mut header = Self::zeroed();
        // Later versions may have more.
        let bytes = &mut bytemuck::bytes_of_mut(&mut header)[..size.min(size_of::<Self>())];
        let result = file.read_at(0, bytes).and_then(|count| {
            if count == bytes.len() {
                Ok(())
            } else {
                Err(invalid(description::INVALID_SIZE))
            }
        });
        result.map_err(Failure::because("Couldn't read file"))?;
        Ok(header)
    }

    /// Whether the plugin can run here at all.
    pub fn check_platform(&self, is_homebrew: bool) -> core::result::Result<(), Failure> {
        if self.info.flags.is_only_for_emulators() {
            let message = "Plugin is only compatible with emulators";
            return Err(Failure::new(FAILED, message));
        }
        if is_homebrew && !self.info.flags.contains(Flags::ALLOW_HOMEBREW) {
            // This happens all the time.
            return Err(Failure {
                code: FAILED,
                message: Message::None,
            });
        }
        Ok(())
    }

    /// Whether the plugin is for the game with this low half of the title ID.
    #[doc(alias("CheckPluginCompatibility", "Read_3gx_IsTargetCompatible"))]
    pub fn check_title(
        &self,
        file: &mut impl Source,
        title: u32,
    ) -> core::result::Result<(), Failure> {
        let has_title = self
            .has_title(file, title)
            .map_err(Failure::because("Couldn't read file"))?;
        if has_title || self.titles.count == 0 {
            return Ok(());
        }
        Err(Failure {
            code: FAILED,
            message: Message::WrongGame,
        })
    }

    fn has_title(&self, file: &mut impl Source, title: u32) -> Result<bool> {
        let List { count, offset } = self.titles;
        let mut titles = [0u32; 32];
        for start in (0..count).step_by(titles.len()) {
            let part = &mut titles[..(count - start).min(32) as usize];
            let bytes = bytemuck::cast_slice_mut::<_, u8>(part);
            // Files are smaller than the address space, so this reads nothing after a wrap.
            let offset = u64::from(offset) + u64::from(start) * 4;
            let count = match u32::try_from(offset) {
                Ok(offset) => file.read_at(offset, bytes)?,
                Err(_) => 0,
            };
            if count != bytes.len() {
                return Err(invalid(description::INVALID_SIZE));
            }
            if part.contains(&title) {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

impl List {
    /// The start of a text, up to the first zero byte. Empty if it cannot be read.
    #[doc(alias = "Read_3gx_String")]
    fn read_text(&self, file: &mut impl Source, text: &mut ShortText) {
        text.fill(0);
        let length = (self.count as usize).min(text.len() - 1);
        if file.read_at(self.offset, &mut text[..length]).is_err() {
            text.fill(0);
        }
    }
}

fn header_size(file: &mut impl Source) -> core::result::Result<usize, Failure> {
    let read = Failure::because("Couldn't read file.");

    let mut start = [0; 8];
    file.read_at(0, &mut start).map_err(&read)?;
    let [m0, m1, m2, m3, version @ ..] = start;
    if u32::from_le_bytes([m0, m1, m2, m3]) != MAGIC {
        let message = "Invalid plugin file\nNot a valid 3GX plugin format!";
        return Err(Failure::new(invalid(1), message));
    }
    if version == OLD_VERSION {
        return Ok(OLD_HEADER_SIZE);
    }
    // The difference counts, so versions far enough away are on the other side.
    let distance = u32::from_be_bytes(version).wrapping_sub(u32::from_be_bytes(VERSION));
    if (distance as i32) < 0 {
        let message = "Outdated plugin file\nCheck for an updated plugin.";
        return Err(Failure::new(invalid(2), message));
    }
    if distance != 0 {
        let message = "Outdated plugin loader\nCheck for Luma3DS updates.";
        return Err(Failure::new(invalid(3), message));
    }

    let mut size = [0; 2];
    let offset = offset_of!(Header, header_size) as u32;
    let count = file.read_at(offset, &mut size).map_err(&read)?;
    let size = usize::from(u16::from_le_bytes(size));
    if count != 2 || size < OLD_HEADER_SIZE {
        let message = "Invalid plugin file\nThe 3GX header is invalid.";
        return Err(Failure::new(invalid(4), message));
    }
    Ok(size)
}

#[cfg(test)]
mod tests {
    extern crate std;

    use std::string::ToString;
    use std::vec;
    use std::vec::Vec;

    use super::*;

    impl Source for Vec<u8> {
        fn read_at(&mut self, offset: u32, data: &mut [u8]) -> Result<usize> {
            let rest = self.get(offset as usize..).unwrap_or_default();
            let count = rest.len().min(data.len());
            data[..count].copy_from_slice(&rest[..count]);
            Ok(count)
        }
    }

    /// A header of this format. The bytes of its fields are their offsets.
    fn file(format: &[u8; 8], header_size: u16, length: usize) -> Vec<u8> {
        let mut file: Vec<u8> = (0..length).map(|offset| offset as u8).collect();
        file[..8].copy_from_slice(format);
        file[12..14].copy_from_slice(&header_size.to_le_bytes());
        file
    }

    fn code(format: &[u8; 8], header_size: u16, length: usize) -> u32 {
        Header::read(&mut file(format, header_size, length)).map_or_else(|f| f.code.0 as u32, |_| 0)
    }

    #[test]
    fn reads_current_and_old_headers() {
        let header = Header::read(&mut file(b"3GX$0003", 0x9C, 0x9C)).unwrap();
        assert_eq!(header.version, 0x0B0A_0908);
        assert_eq!(header.info.flags.bits(), 0x3332_3130);
        assert_eq!(header.program.load_function, 0x7776_7574);
        assert_eq!(
            [header.data_offset, header.data_size],
            [0x9796_9594, 0x9B9A_9998]
        );

        // The old one has no size, and nothing after the symbols.
        let header = Header::read(&mut file(b"3GX$0002", 0, 0x94)).unwrap();
        assert_eq!(header.symbol_name_offset, 0x9392_9190);
        assert_eq!([header.data_offset, header.data_size], [0; 2]);
        // Fields that a file leaves out are zero.
        let header = Header::read(&mut file(b"3GX$0003", 0x98, 0x9C)).unwrap();
        assert_eq!([header.data_offset, header.data_size], [0x9796_9594, 0]);
        assert!(Header::read(&mut file(b"3GX$0003", 0xFFFF, 0x9C)).is_ok());
    }

    #[test]
    fn tells_what_is_wrong_with_a_header() {
        assert_eq!(code(b"3DSX0003", 0x9C, 0x9C), 0xD8E0_7401);
        assert_eq!(code(b"3GX$0001", 0x9C, 0x9C), 0xD8E0_7402);
        assert_eq!(code(b"3GX$0004", 0x9C, 0x9C), 0xD8E0_7403);
        assert_eq!(code(b"3GX$0003", 0x93, 0x9C), 0xD8E0_7404);
        assert_eq!(
            code(b"3GX$0003", 0x9C, 0x9B),
            invalid(description::INVALID_SIZE).0 as u32
        );
        // Far away versions are on the other side.
        assert_eq!(code(b"3GX$\xFF\xFF\xFF\xFF", 0x9C, 0x9C), 0xD8E0_7402);
    }

    #[test]
    fn finds_titles_in_each_part_of_the_list() {
        let mut header = Header::zeroed();
        let mut file = vec![0; 7];
        file.extend((0..70u32).flat_map(|title| (title + 1).to_le_bytes()));
        header.titles = List {
            count: 70,
            offset: 7,
        };
        for title in [1, 32, 33, 70] {
            assert_eq!(header.check_title(&mut file, title), Ok(()));
        }
        let failure = header.check_title(&mut file, 71).unwrap_err();
        assert_eq!(
            (failure.code, failure.message),
            (FAILED, Message::WrongGame)
        );

        // The list goes on after the end of the file. What comes before counts.
        header.titles.count = 100;
        assert_eq!(header.check_title(&mut file, 64), Ok(()));
        let failure = header.check_title(&mut file, 65).unwrap_err();
        assert_eq!(failure.message, Message::Text("Couldn't read file"));

        header.titles.count = 0;
        assert_eq!(header.check_title(&mut file, 71), Ok(()));
    }

    #[test]
    fn checks_where_a_plugin_works() {
        let mut header = Header::zeroed();
        assert_eq!(header.check_platform(false), Ok(()));
        assert_eq!(
            header.check_platform(true).unwrap_err().message,
            Message::None
        );
        header.info.flags = Flags::ALLOW_HOMEBREW;
        assert_eq!(header.check_platform(true), Ok(()));
        header.info.flags = Flags::from_bits_retain(1 << 4);
        assert!(header.check_platform(false).is_err());
        // For consoles, and for both.
        header.info.flags = Flags::from_bits_retain(2 << 4);
        assert_eq!(header.check_platform(false), Ok(()));
    }

    #[test]
    fn computes_sizes() {
        let sizes = [0, 1, 2, 3].map(|size| Flags::from_bits_retain(size << 2).memory_size());
        assert_eq!(sizes, [0x50_0000, 0x20_0000, 0xA0_0000, 0x50_0000]);

        let mut program = Program::zeroed();
        assert_eq!(program.memory_size(), 0x1000);
        // One more page than needed if it fits exactly.
        program.bss_size = 0xF00;
        assert_eq!(program.memory_size(), 0x2000);
        program.code_size = u32::MAX;
        program.data_size = 2;
        assert_eq!(program.memory_size(), 0x1_0000_2000);
        assert_eq!(program.file_size(), 1);
    }

    #[test]
    fn names_a_plugin_for_another_game() {
        let mut file =
            b"A very long name that goes on for more than sixty-three characters\0Me\0?".to_vec();
        let mut header = Header::zeroed();
        header.info.title = List {
            count: 66,
            offset: 0,
        };
        header.info.author = List {
            count: 4,
            offset: 67,
        };
        let mut names = Names::EMPTY;
        names.read(&mut file, &header);
        assert_eq!(
            names.to_string(),
            "The plugin - A very long name that goes on for more than sixty-three charact -\n\
             is not compatible with this game.\nContact \"Me\" for more infos."
        );
    }
}
