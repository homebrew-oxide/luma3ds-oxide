// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! What plugins and programs exchange with the loader.

use core::ffi::CStr;

use bytemuck::{Pod, Zeroable};
use luma_menu::format::Text;

/// Start of the memory of a plugin. The plugin reads and changes it.
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct PluginHeader {
    /// [`crate::format::MAGIC`].
    pub magic: u32,
    pub version: u32,
    #[doc(alias = "heapVA")]
    pub heap_address: u32,
    pub heap_size: u32,
    /// With this header, in whole pages.
    #[doc(alias = "exeSize")]
    pub program_size: u32,
    /// 1 for the plugin of all games that have no own one.
    pub is_default_plugin: u32,
    /// Where an [`Event`](crate::events::Event) appears, and where the plugin answers. Not cached.
    #[doc(alias = "plgldrEvent")]
    pub event_address: u32,
    #[doc(alias = "plgldrReply")]
    pub reply_address: u32,
    /// Set by plugins that want to know about the HOME menu.
    pub notify_home_event: u8,
    padding: [u8; 7],
    /// Nanoseconds that the loader waits for an answer.
    pub wait_for_reply_timeout: i64,
    /// Handle of the plugin to the additional data in its file.
    #[doc(alias = "builtinDataFileHandle")]
    pub data_file: u32,
    reserved: [u32; 19],
    /// Whatever the program that chose the plugin has for it.
    pub config: [u32; 32],
}

const _: () = assert!(size_of::<PluginHeader>() == 0x100);

impl PluginHeader {
    pub const EMPTY: Self = Self {
        magic: 0,
        version: 0,
        heap_address: 0,
        heap_size: 0,
        program_size: 0,
        is_default_plugin: 0,
        event_address: 0,
        reply_address: 0,
        notify_home_event: 0,
        padding: [0; 7],
        wait_for_reply_timeout: 0,
        data_file: 0,
        reserved: [0; 19],
        config: [0; 32],
    };
}

/// How the memory for the plugin is found on an Old 3DS.
#[doc(alias = "PluginMemoryStrategy")]
#[repr(transparent)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Pod, Zeroable)]
pub struct MemoryStrategy(pub u8);

impl MemoryStrategy {
    /// Memory of the system. The HOME menu needs it, so it goes to a file while that is open.
    #[doc(alias = "PLG_STRATEGY_SWAP")]
    pub const SWAP: Self = Self(0);
    /// Memory of the game, which starts with a larger memory mode.
    #[doc(alias = "PLG_STRATEGY_MODE3")]
    pub const LARGER_MODE: Self = Self(1);
    /// Like [`Self::SWAP`] without the file.
    #[doc(alias = "PLG_STRATEGY_NONE")]
    pub const NONE: Self = Self(2);
}

/// The plugin that a program chose for a game.
#[doc(alias = "PluginLoadParameters")]
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct LoadParameters {
    /// Not zero to start without a signal on the screen.
    pub no_flash: u8,
    pub memory_strategy: MemoryStrategy,
    /// Not zero if they count for more than one start.
    pub persistent: u8,
    padding: u8,
    /// Low half of the title ID of the game, or zero for the next game.
    #[doc(alias = "lowTitleId")]
    pub title: u32,
    pub path: PathText,
    pub config: [u32; 32],
}

const _: () = assert!(size_of::<LoadParameters>() == 0x188);

impl LoadParameters {
    /// The first word of the file that keeps persistent parameters.
    #[doc(alias = "PERS_USER_FILE_MAGIC")]
    pub const MAGIC: u32 = u32::from_le_bytes(*b"PERS");

    pub const EMPTY: Self = Self {
        no_flash: 0,
        memory_strategy: MemoryStrategy::SWAP,
        persistent: 0,
        padding: 0,
        title: 0,
        path: PathText::EMPTY,
        config: [0; 32],
    };

    /// Takes over the bytes of `flags`, which are the first three fields.
    pub fn set_flags(&mut self, flags: u32) {
        let [no_flash, memory_strategy, persistent, _] = flags.to_le_bytes();
        self.no_flash = (no_flash != 0).into();
        self.memory_strategy = MemoryStrategy(memory_strategy);
        self.persistent = persistent & 1;
    }

    /// Whether they are for the game with this low half of the title ID.
    pub const fn is_for(&self, title: u32) -> bool {
        self.title == 0 || self.title == title
    }
}

/// Path of a file with up to 255 bytes and a zero at the end.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct PathText([u8; 256]);

impl PathText {
    const SIZE: usize = size_of::<Self>();
    pub const EMPTY: Self = Self([0; Self::SIZE]);

    /// Takes the bytes before the first zero, as far as there is room.
    pub fn set(&mut self, bytes: impl IntoIterator<Item = u8>) {
        self.0.fill(0);
        let bytes = bytes.into_iter().take_while(|&byte| byte != 0);
        for (target, byte) in self.0[..Self::SIZE - 1].iter_mut().zip(bytes) {
            *target = byte;
        }
    }

    /// Changes it to the folder with the plugin for a title.
    pub fn set_folder_of(&mut self, title: u64) {
        let path = Text::<32>::new(format_args!("/luma/plugins/{title:016X}"));
        self.set(path.as_bytes().iter().copied());
    }

    /// Adds bytes at the end, as far as there is room.
    pub fn push(&mut self, bytes: &[u8]) {
        let length = self.as_c_str().count_bytes();
        for (target, &byte) in self.0[length..Self::SIZE - 1].iter_mut().zip(bytes) {
            *target = byte;
        }
    }

    /// Adds a zero for the case that a file has none.
    pub const fn terminate(&mut self) {
        self.0[Self::SIZE - 1] = 0;
    }

    /// # Panics
    ///
    /// Without a zero.
    pub fn as_c_str(&self) -> &CStr {
        CStr::from_bytes_until_nul(&self.0).expect("the last byte is zero")
    }
}

#[cfg(test)]
mod tests {
    extern crate std;

    use std::vec;

    use super::*;

    fn path(bytes: &[u8]) -> PathText {
        let mut path = PathText([b'?'; 256]);
        path.set(bytes.iter().copied());
        path
    }

    #[test]
    fn paths_stay_in_their_room() {
        assert_eq!(path(b"/a.3gx\0b").as_c_str(), c"/a.3gx");
        assert_eq!(path(b"").as_c_str(), c"");
        let mut long = path(&vec![b'a'; 300]);
        assert_eq!(long.as_c_str().count_bytes(), 255);
        long.push(b"b");
        assert_eq!(long.as_c_str().to_bytes(), vec![b'a'; 255]);

        let mut without_end = PathText([b'a'; 256]);
        without_end.terminate();
        assert_eq!(without_end.as_c_str().count_bytes(), 255);
    }

    #[test]
    fn builds_the_path_of_a_plugin() {
        let mut path = path(b"something longer than the path that takes its place");
        path.set_folder_of(0x0004_0000_00AB_CD00);
        path.push(b"/");
        path.push(b"x.3gx");
        assert_eq!(path.as_c_str(), c"/luma/plugins/0004000000ABCD00/x.3gx");
    }

    #[test]
    fn splits_flags() {
        let mut parameters = LoadParameters::EMPTY;
        parameters.set_flags(0xFF03_0180);
        assert_eq!(parameters.no_flash, 1);
        assert_eq!(parameters.memory_strategy, MemoryStrategy::LARGER_MODE);
        assert_eq!((parameters.persistent, parameters.padding), (1, 0));
        parameters.set_flags(0x0002_0200);
        assert_eq!((parameters.no_flash, parameters.persistent), (0, 0));
        assert_eq!(parameters.memory_strategy, MemoryStrategy::NONE);
    }

    #[test]
    fn parameters_are_for_one_or_the_next_game() {
        let mut parameters = LoadParameters::EMPTY;
        assert!(parameters.is_for(5));
        parameters.title = 5;
        assert!(parameters.is_for(5) && !parameters.is_for(6));
    }
}
