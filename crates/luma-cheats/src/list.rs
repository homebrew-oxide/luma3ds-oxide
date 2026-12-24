// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2021 Aurora Wright, TuxSH
//! The cheats of one title and the text file that they come from.

use bitflags::bitflags;
use bytemuck::{Pod, Zeroable};

use crate::engine::{self, Game, Random, SCRATCH_SIZE};

/// Memory for all cheats of a title.
#[doc(alias = "cheatBuffer")]
const WORDS: usize = 0x8000 / size_of::<u64>();
const ENTRY_WORDS: usize = size_of::<Entry>() / size_of::<u64>();
const NAME_SIZE: usize = 39;
const LINE_SIZE: usize = 1024;

bitflags! {
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Pod, Zeroable)]
    #[repr(transparent)]
    struct Flags: u8 {
        const ACTIVE = 1 << 0;
        const VALID = 1 << 1;
        const HAS_KEYS = 1 << 2;
    }
}

/// What lies in front of the codes of a cheat.
#[doc(alias = "CheatDescription")]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
#[repr(C)]
struct Entry {
    flags: Flags,
    name: [u8; NAME_SIZE],
    codes: u32,
    storage: Storage,
}

/// Two values that a cheat keeps from one run to the next.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Pod, Zeroable)]
#[repr(C)]
pub(crate) struct Storage {
    pub values: [u32; 2],
    /// Index of the one that conditions use.
    pub active: u32,
}

// The size decides how many cheats a file can have.
const _: () = assert!(size_of::<Entry>() == 56);

/// One cheat of a [`CheatList`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cheat<'a> {
    /// Up to 38 bytes from the file, without the zero at the end.
    pub name: &'a [u8],
    pub is_active: bool,
    /// Whether all codes of the last run worked.
    pub is_valid: bool,
    /// Whether a code asks for buttons.
    #[doc(alias = "hasKeyCode")]
    pub has_keys: bool,
    /// Each has the first number of its line in the high half.
    pub codes: &'a [u64],
}

/// All cheats of one title, in a fixed amount of memory.
#[derive(Debug)]
pub struct CheatList {
    /// The entries, each followed by its codes.
    words: [u64; WORDS],
    /// Where the entries start.
    starts: [u16; 256],
    /// Wraps around like in the original, so of more than 255 cheats only the last ones are there.
    len: u8,
    scratch: [u8; SCRATCH_SIZE],
}

impl CheatList {
    pub const fn new() -> Self {
        Self {
            words: [0; WORDS],
            starts: [0; 256],
            len: 0,
            scratch: [0; SCRATCH_SIZE],
        }
    }

    pub const fn len(&self) -> usize {
        self.len as usize
    }

    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub const fn clear(&mut self) {
        self.len = 0;
    }

    /// # Panics
    ///
    /// Like all methods with an index, if there is no such cheat.
    pub fn get(&self, index: usize) -> Cheat<'_> {
        let (entry, codes) = self.words[self.start(index)..].split_at(ENTRY_WORDS);
        let entry: &Entry = bytemuck::from_bytes(bytemuck::cast_slice(entry));
        let length = entry.name.iter().take_while(|&&byte| byte != 0).count();
        Cheat {
            name: &entry.name[..length],
            is_active: entry.flags.contains(Flags::ACTIVE),
            is_valid: entry.flags.contains(Flags::VALID),
            has_keys: entry.flags.contains(Flags::HAS_KEYS),
            codes: &codes[..entry.codes as usize],
        }
    }

    pub fn iter(&self) -> impl Iterator<Item = Cheat<'_>> {
        (0..self.len()).map(|index| self.get(index))
    }

    pub fn set_active(&mut self, index: usize, is_active: bool) {
        let start = self.start(index);
        self.entry(start).0.flags.set(Flags::ACTIVE, is_active);
    }

    /// Runs a cheat once. Returns whether all of its codes worked. It stops at the first that does
    /// not.
    #[doc(alias = "Cheat_ApplyCheat")]
    pub fn run(&mut self, index: usize, game: &mut impl Game, random: &mut Random) -> bool {
        let start = self.start(index);
        let (entry, codes) = split(&mut self.words[start..]);
        let count = entry.codes as usize;
        let storage = &mut entry.storage;
        let is_valid = engine::run(codes, count, storage, &mut self.scratch, game, random);
        entry.flags.set(Flags::VALID, is_valid);
        is_valid
    }

    /// Replaces the cheats with those of a file. `read` gives its next bytes, none at the end.
    ///
    /// Fails if already the first read does. The list is empty then. A later error leaves the
    /// cheats before it.
    #[doc(alias = "Cheat_LoadCheatsIntoMemory")]
    pub fn load<E>(
        &mut self,
        read: impl FnMut(&mut [u8]) -> core::result::Result<usize, E>,
    ) -> core::result::Result<(), E> {
        self.clear();
        let mut reader = Reader::new(read)?;
        let mut line = [0; LINE_SIZE];
        let mut used = 0;
        // Start of the cheat that gets the codes.
        let mut current = None;
        while let Ok((length, is_last)) = reader.line(&mut line) {
            let text = trim_end(&line[..length]);
            let stripped = trim_start(text);
            if !stripped.is_empty() && stripped[0] != b'#' {
                let has_room = if let Some(code) = parse_code(stripped) {
                    self.add_code(code, current, &mut used)
                } else {
                    self.add_name(text, &mut current, &mut used)
                };
                if !has_room {
                    break;
                }
            }
            if is_last {
                break;
            }
        }
        if !self.is_empty() && self.get(self.len() - 1).codes.is_empty() {
            self.len -= 1;
        }
        self.scratch.fill(0);
        Ok(())
    }

    /// Returns false if the memory is full, which also drops the last cheat. `used` counts the
    /// words of all cheats.
    #[doc(alias = "Cheat_AddCode")]
    fn add_code(&mut self, code: u64, current: Option<usize>, used: &mut usize) -> bool {
        if *used + 1 >= WORDS {
            self.len = self.len.wrapping_sub(1);
            return false;
        }
        if let Some(start) = current {
            let (entry, codes) = self.entry(start);
            codes[entry.codes as usize] = code;
            entry.codes += 1;
            if code >> 32 == 0xDD00_0000 {
                entry.flags |= Flags::HAS_KEYS;
            }
            *used += 1;
        }
        true
    }

    /// Starts a cheat, or renames the current one if it has no codes yet.
    #[doc(alias = "Cheat_AllocCheat")]
    fn add_name(&mut self, name: &[u8], current: &mut Option<usize>, used: &mut usize) -> bool {
        let start = match *current {
            Some(start) if self.entry(start).0.codes == 0 => start,
            _ => {
                if *used + ENTRY_WORDS >= WORDS {
                    return false;
                }
                *used += ENTRY_WORDS;
                let start = self.end();
                self.starts[self.len()] = start as u16;
                self.len = self.len.wrapping_add(1);
                *self.entry(start).0 = Entry {
                    flags: Flags::VALID,
                    ..Entry::zeroed()
                };
                start
            }
        };
        *current = Some(start);
        let entry = self.entry(start).0;
        let length = name.len().min(NAME_SIZE - 1);
        entry.name = [0; NAME_SIZE];
        entry.name[..length].copy_from_slice(&name[..length]);
        true
    }

    /// Where the next cheat goes.
    fn end(&mut self) -> usize {
        let Some(last) = self.len().checked_sub(1) else {
            return 0;
        };
        let start = self.start(last);
        start + ENTRY_WORDS + self.entry(start).0.codes as usize
    }

    fn start(&self, index: usize) -> usize {
        usize::from(self.starts[..self.len()][index])
    }

    fn entry(&mut self, start: usize) -> (&mut Entry, &mut [u64]) {
        split(&mut self.words[start..])
    }
}

impl Default for CheatList {
    fn default() -> Self {
        Self::new()
    }
}

fn split(words: &mut [u64]) -> (&mut Entry, &mut [u64]) {
    let (entry, codes) = words.split_at_mut(ENTRY_WORDS);
    (
        bytemuck::from_bytes_mut(bytemuck::cast_slice_mut(entry)),
        codes,
    )
}

const fn is_blank(byte: &u8) -> bool {
    matches!(byte, b' ' | b'\t')
}

fn trim_start(line: &[u8]) -> &[u8] {
    let blanks = line.iter().take_while(|byte| is_blank(byte)).count();
    &line[blanks..]
}

fn trim_end(line: &[u8]) -> &[u8] {
    let blanks = line.iter().rev().take_while(|byte| is_blank(byte)).count();
    &line[..line.len() - blanks]
}

/// Two hexadecimal numbers of eight digits with a space between them.
#[doc(alias("Cheat_IsCodeLine", "Cheat_GetCode"))]
fn parse_code(line: &[u8]) -> Option<u64> {
    let line: &[u8; 17] = line.try_into().ok()?;
    if line[8] != b' ' {
        return None;
    }
    let mut digits = line[..8].iter().chain(&line[9..]);
    digits.try_fold(0, |code, &digit| {
        let digit = char::from(digit).to_digit(16)?;
        Some(code << 4 | u64::from(digit))
    })
}

/// Reads a file in blocks and takes it apart into lines.
#[doc(alias = "BufferedFile")]
struct Reader<R> {
    read: R,
    block: [u8; 512],
    position: usize,
    end: usize,
}

impl<E, R: FnMut(&mut [u8]) -> core::result::Result<usize, E>> Reader<R> {
    #[doc(alias = "BufferedFile_Open")]
    fn new(read: R) -> core::result::Result<Self, E> {
        let mut this = Self {
            read,
            block: [0; 512],
            position: 0,
            end: 0,
        };
        this.fill()?;
        Ok(this)
    }

    fn fill(&mut self) -> core::result::Result<(), E> {
        self.end = (self.read)(&mut self.block)?;
        self.position = 0;
        Ok(())
    }

    /// The next block is read together with the last byte of this one, which is lost if that fails.
    #[doc(alias = "BufferedFile_Read")]
    fn next(&mut self) -> core::result::Result<Option<u8>, E> {
        if self.end == 0 {
            return Ok(None);
        }
        let byte = self.block[self.position];
        self.position += 1;
        if self.position == self.end {
            self.fill()?;
        }
        Ok(Some(byte))
    }

    /// Returns the length of the next line and whether it is the last. A zero byte ends the file.
    /// What does not fit in `line` counts as another line.
    #[doc(alias = "Cheat_ReadLine")]
    fn line(&mut self, line: &mut [u8]) -> core::result::Result<(usize, bool), E> {
        let mut length = 0;
        while length < line.len() {
            match self.next()? {
                None | Some(0) => return Ok((length, true)),
                Some(b'\n') => {
                    if length > 0 && line[length - 1] == b'\r' {
                        length -= 1;
                    }
                    return Ok((length, false));
                }
                Some(byte) => line[length] = byte,
            }
            length += 1;
        }
        Ok((length, false))
    }
}
