// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! The process object, whose layout depends on the console and the version of the kernel.

use core::mem::offset_of;

use bitflags::bitflags;

use crate::objects::{HandleTable, InterruptEvent, LinkedList, ObjectMutex, SynchronizationObject};
use crate::{KernelVersion, layout};

/// Memory of a process on a New 3DS.
#[doc(alias = "KProcessHwInfoN3DS")]
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct MemoryNew3ds {
    pub mutex: ObjectMutex,
    pub flush_tlb_on_core: [u32; 4],
    pub blocks: LinkedList,
    pub unknown_24: [u32; 2],
    pub translation_table_base: u32,
    pub context_id: u8,
    pub flush_whole_tlb: u8,
    pub is_loaded_application: u8,
    pub _padding: u8,
    pub unknown_34: u32,
    pub end_of_user_memory: u32,
    pub linear_memory: u32,
    pub unknown_40: u32,
    pub mmu_table_size: u32,
    pub mmu_table: u32,
}
layout!(MemoryNew3ds, 0x4C, {
    translation_table_base: 0x2C, context_id: 0x30, mmu_table_size: 0x44, mmu_table: 0x48,
});

/// Memory of a process on an Old 3DS since system version 8.0.
#[doc(alias = "KProcessHwInfoO3DS8x")]
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct MemoryOld3ds {
    pub mutex: ObjectMutex,
    pub flush_tlb_on_core: [u32; 2],
    pub blocks: LinkedList,
    pub unknown_1c: [u32; 2],
    pub translation_table_base: u32,
    pub context_id: u8,
    pub flush_whole_tlb: u8,
    pub is_loaded_application: u8,
    pub _padding: u8,
    pub unknown_2c: u32,
    pub end_of_user_memory: u32,
    pub linear_memory: u32,
    pub unknown_38: u32,
    pub mmu_table_size: u32,
    pub mmu_table: u32,
}
layout!(MemoryOld3ds, 0x44, {
    translation_table_base: 0x24, context_id: 0x28, mmu_table_size: 0x3C, mmu_table: 0x40,
});

/// Memory of a process on an Old 3DS before system version 8.0.
#[doc(alias = "KProcessHwInfoO3DSPre8x")]
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct MemoryOld3dsBefore8 {
    pub mutex: ObjectMutex,
    pub flush_tlb_on_core: [u32; 2],
    pub blocks: LinkedList,
    pub unknown_1c: [u32; 2],
    pub translation_table_base: u32,
    pub context_id: u8,
    pub flush_whole_tlb: u8,
    pub is_loaded_application: u8,
    pub _padding: u8,
    pub unknown_2c: u32,
    pub end_of_user_memory: u32,
    pub mmu_table_size: u32,
    pub mmu_table: u32,
}
layout!(MemoryOld3dsBefore8, 0x3C, {
    translation_table_base: 0x24, context_id: 0x28, mmu_table_size: 0x34, mmu_table: 0x38,
});

/// `M` is the structure for the memory of the process.
#[doc(alias = "KProcess")]
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct Process<M> {
    pub synchronization: SynchronizationObject,
    pub sendable_event: InterruptEvent,
    #[doc(alias = "hwInfo")]
    pub memory: M,
    pub thread_context_size: u32,
    pub local_storage_pages: LinkedList,
    pub unknown_78: u32,
    pub ideal_processor: i32,
    /// Null unless something debugs the process.
    pub debug: u32,
    pub resource_limit: u32,
    pub status: u8,
    pub affinity_mask: u8,
    pub _padding: u16,
    pub thread_count: i16,
    pub max_thread_count: i16,
    pub allowed_supervisor_calls: [u32; 4],
    pub interrupt_flags: [u32; 4],
    pub kernel_flags: u32,
    pub handle_table_size: u16,
    pub kernel_release_version: u16,
    pub code_set: u32,
    pub id: u32,
    pub creation_time: i64,
    pub main_thread: u32,
    pub enabled_interrupts: [u32; 4],
    pub handle_table: HandleTable,
    /// [`ProcessFlags`]. This and the next field are not used by the official kernel.
    pub flags: u32,
    /// Handle of the process itself for the event that tells about [`ProcessFlags::MEMORY_CHANGED`].
    #[doc(alias = "onMemoryLayoutChangeEvent")]
    pub memory_change_event: u32,
    pub unknown_23c: [u8; 44],
    pub unused: u64,
}
layout!(Process<MemoryNew3ds>, 0x270, {
    memory: 0x1C, debug: 0x80, kernel_flags: 0xB0, code_set: 0xB8, id: 0xBC, main_thread: 0xC8,
    handle_table: 0xDC, flags: 0x234, memory_change_event: 0x238, unused: 0x268,
});
layout!(Process<MemoryOld3ds>, 0x268, {
    memory: 0x1C, debug: 0x78, kernel_flags: 0xA8, code_set: 0xB0, id: 0xB4, main_thread: 0xC0,
    handle_table: 0xD4, flags: 0x22C, memory_change_event: 0x230, unused: 0x260,
});
layout!(Process<MemoryOld3dsBefore8>, 0x260, {
    memory: 0x1C, debug: 0x70, kernel_flags: 0xA0, code_set: 0xA8, id: 0xAC, main_thread: 0xB8,
    handle_table: 0xCC, flags: 0x224, memory_change_event: 0x228, unused: 0x258,
});

bitflags! {
    /// What the extension keeps about a process.
    #[doc(alias = "KProcess_CustomFlags")]
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct ProcessFlags: u32 {
        /// All memory of the process is readable, writable and executable.
        #[doc(alias = "ForceRWXPages")]
        const ALL_ACCESS = 1 << 0;
        #[doc(alias = "SignalOnMemLayoutChanges")]
        const SIGNAL_MEMORY_CHANGES = 1 << 1;
        #[doc(alias = "SignalOnExit")]
        const SIGNAL_EXIT = 1 << 2;
        /// The memory layout has changed since the last signal.
        #[doc(alias = "MemLayoutChanged")]
        const MEMORY_CHANGED = 1 << 16;
        const _ = !0;
    }
}

/// Offset of [`Process::memory`], the same in all versions.
pub const MEMORY_OFFSET: u32 = 0x1C;

/// Offsets from the start of a process object that depend on the console and the version.
#[doc(alias("KPROCESS_OFFSETOF", "KPROCESSHWINFO_OFFSETOF"))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProcessLayout {
    pub translation_table_base: u16,
    pub context_id: u16,
    pub mmu_table_size: u16,
    pub mmu_table: u16,
    pub debug: u16,
    pub kernel_flags: u16,
    pub code_set: u16,
    pub id: u16,
    pub main_thread: u16,
    pub handle_table: u16,
    pub flags: u16,
    pub memory_change_event: u16,
}

macro_rules! process_layout {
    ($memory:ident) => {{
        type P = Process<$memory>;
        assert!(offset_of!(P, memory) == MEMORY_OFFSET as usize);
        ProcessLayout {
            translation_table_base: offset_of!(P, memory.translation_table_base) as u16,
            context_id: offset_of!(P, memory.context_id) as u16,
            mmu_table_size: offset_of!(P, memory.mmu_table_size) as u16,
            mmu_table: offset_of!(P, memory.mmu_table) as u16,
            debug: offset_of!(P, debug) as u16,
            kernel_flags: offset_of!(P, kernel_flags) as u16,
            code_set: offset_of!(P, code_set) as u16,
            id: offset_of!(P, id) as u16,
            main_thread: offset_of!(P, main_thread) as u16,
            handle_table: offset_of!(P, handle_table) as u16,
            flags: offset_of!(P, flags) as u16,
            memory_change_event: offset_of!(P, memory_change_event) as u16,
        }
    }};
}

impl ProcessLayout {
    pub const NEW_3DS: Self = process_layout!(MemoryNew3ds);
    pub const OLD_3DS: Self = process_layout!(MemoryOld3ds);
    pub const OLD_3DS_BEFORE_8: Self = process_layout!(MemoryOld3dsBefore8);

    pub const fn new(is_new_3ds: bool, version: KernelVersion) -> &'static Self {
        if is_new_3ds {
            &Self::NEW_3DS
        } else if version.minor() >= 44 {
            &Self::OLD_3DS
        } else {
            &Self::OLD_3DS_BEFORE_8
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_depends_on_console_and_version() {
        let version = |minor: u32| KernelVersion(2 << 24 | minor << 16 | 3 << 8);
        assert_eq!(
            ProcessLayout::new(true, version(43)),
            &ProcessLayout::NEW_3DS
        );
        assert_eq!(
            ProcessLayout::new(false, version(44)),
            &ProcessLayout::OLD_3DS
        );
        assert_eq!(
            ProcessLayout::new(false, version(43)),
            &ProcessLayout::OLD_3DS_BEFORE_8
        );
        assert_eq!(ProcessLayout::NEW_3DS.mmu_table, 0x1C + 0x48);
        assert_eq!(ProcessLayout::OLD_3DS.context_id, 0x1C + 0x28);
        assert_eq!(ProcessLayout::OLD_3DS_BEFORE_8.mmu_table_size, 0x1C + 0x34);
    }
}
