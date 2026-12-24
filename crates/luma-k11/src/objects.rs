// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! Objects of the official kernel whose layout is the same in all versions.
//!
//! Pointers are `u32` values, so that the layouts are the same on every computer.

use crate::layout;

/// Start of every object that handles can refer to.
#[doc(alias = "KAutoObject")]
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct AutoObject {
    pub vtable: u32,
    pub reference_count: u32,
}
layout!(AutoObject, 0x8, { vtable: 0x0, reference_count: 0x4 });

/// Functions of an [`AutoObject`].
#[doc(alias = "Vtable__KAutoObject")]
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct AutoObjectVtable {
    pub unknown_0: [u32; 2],
    pub destructor: u32,
    pub subtract_resource: u32,
    pub decrement_reference_count: u32,
    pub parent_process: u32,
    /// Only since system version 9.0.
    pub class_token: u32,
    /// Only before system version 9.0.
    pub class_name: u32,
    pub unknown_20: [u32; 2],
}
layout!(AutoObjectVtable, 0x28, {
    destructor: 0x8, decrement_reference_count: 0x10, class_token: 0x18, class_name: 0x1C,
});

#[doc(alias = "KClassToken")]
#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub struct ClassToken {
    pub name: u32,
    /// One of [`class_token`].
    pub flags: u8,
    pub _padding: [u8; 3],
}
layout!(ClassToken, 0x8, { name: 0x0, flags: 0x4 });

/// Values of [`ClassToken::flags`].
pub mod class_token {
    pub const AUTO_OBJECT: u8 = 0x00;
    pub const SYNCHRONIZATION_OBJECT: u8 = 0x01;
    pub const EVENT: u8 = 0x1F;
    pub const SEMAPHORE: u8 = 0x2F;
    pub const TIMER: u8 = 0x35;
    pub const MUTEX: u8 = 0x39;
    pub const DEBUG: u8 = 0x4D;
    pub const SERVER_PORT: u8 = 0x55;
    pub const DMA_OBJECT: u8 = 0x59;
    pub const CLIENT_PORT: u8 = 0x65;
    pub const CODE_SET: u8 = 0x68;
    pub const SESSION: u8 = 0x70;
    pub const THREAD: u8 = 0x8D;
    pub const SERVER_SESSION: u8 = 0x95;
    pub const ADDRESS_ARBITER: u8 = 0x98;
    pub const CLIENT_SESSION: u8 = 0xA5;
    pub const PORT: u8 = 0xA8;
    pub const SHARED_MEMORY: u8 = 0xB0;
    pub const PROCESS: u8 = 0xC5;
    pub const RESOURCE_LIMIT: u8 = 0xC8;
}

/// Offset of the pointer to the owning process in objects of a class that has one.
pub const fn owner_offset(class_token: u8) -> Option<usize> {
    use core::mem::offset_of;
    Some(match class_token {
        class_token::EVENT => offset_of!(Event, owner),
        class_token::SEMAPHORE => offset_of!(Semaphore, owner),
        class_token::TIMER => offset_of!(Timer, owner),
        class_token::MUTEX => offset_of!(Mutex, owner),
        class_token::DEBUG => offset_of!(Debug, owner),
        class_token::THREAD => offset_of!(Thread, owner),
        class_token::ADDRESS_ARBITER => offset_of!(AddressArbiter, owner),
        class_token::SHARED_MEMORY => offset_of!(SharedMemory, owner),
        _ => return None,
    })
}

#[doc(alias = "KLinkedListNode")]
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct LinkedListNode {
    pub next: u32,
    pub previous: u32,
    /// The object that the node stands for.
    #[doc(alias = "key")]
    pub item: u32,
}
layout!(LinkedListNode, 0xC, { next: 0x0, previous: 0x4, item: 0x8 });

/// Circular list. `first` and `last` take the part of a node without an item.
#[doc(alias = "KLinkedList")]
#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub struct LinkedList {
    pub size: u32,
    pub first: u32,
    pub last: u32,
}
layout!(LinkedList, 0xC, { size: 0x0, first: 0x4, last: 0x8 });

#[doc(alias = "KSynchronizationObject")]
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct SynchronizationObject {
    pub object: AutoObject,
    pub waiting_threads: LinkedList,
}
layout!(SynchronizationObject, 0x14, { object: 0x0, waiting_threads: 0x8 });

/// Two pointers of a queue, or of an entry in one.
#[doc(alias("KThreadLinkedListNode", "KMutexLinkedListNode", "KThreadLinkedList"))]
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct QueueLinks {
    pub first: u32,
    pub last: u32,
}

#[doc(alias("KSynchronizationInterruptEvent", "KSchedulableInterruptEvent"))]
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct InterruptEvent {
    pub vtable: u32,
    pub next: u32,
}

#[doc(alias = "KTimeableInterruptEvent")]
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct TimedInterruptEvent {
    pub event: InterruptEvent,
    /// 64-bit value, split because the structures around it are packed.
    pub timer: [u32; 2],
}

#[doc(alias = "KThread")]
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct Thread {
    pub synchronization: SynchronizationObject,
    pub timed_event: TimedInterruptEvent,
    pub sendable_event: InterruptEvent,
    pub schedulable_event: InterruptEvent,
    /// State in the low four bits, and one bit for each reason not to run. See
    /// [`crate::thread::lock_bit`].
    pub scheduling_mask: u8,
    pub syncing_1: u8,
    pub shall_terminate: u8,
    pub syncing_3: u8,
    pub debug_thread: u32,
    pub base_priority: u32,
    pub waits_for: u32,
    pub wait_result: u32,
    pub mutex: u32,
    pub arbitration_address: u32,
    pub objects_to_wait_for: LinkedList,
    pub mutex_list: u32,
    pub used_mutexes: LinkedList,
    pub dynamic_priority: i32,
    pub core: u32,
    pub preemption_timer: u32,
    pub unknown_78: u32,
    pub is_alive: u8,
    pub has_ended: u8,
    pub affinity_mask: u8,
    pub _padding: u8,
    pub owner: u32,
    pub id: u32,
    pub supervisor_call_registers: u32,
    pub end_of_context: u32,
    pub ideal_processor: i32,
    pub local_storage: u32,
    pub kernel_local_storage: u32,
    pub unknown_9c: u32,
    pub links: QueueLinks,
    pub stolen_threads: u32,
    pub highest_priority: i32,
}
layout!(Thread, 0xB0, {
    timed_event: 0x14, sendable_event: 0x24, schedulable_event: 0x2C, scheduling_mask: 0x34,
    shall_terminate: 0x36, debug_thread: 0x38, mutex: 0x48, objects_to_wait_for: 0x50,
    used_mutexes: 0x60, core: 0x70, is_alive: 0x7C, owner: 0x80, end_of_context: 0x8C,
    local_storage: 0x94, links: 0xA0, highest_priority: 0xAC,
});

#[doc(alias = "KObjectMutex")]
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct ObjectMutex {
    pub owner: u32,
    /// Positive while threads wait.
    pub waiters: i16,
    pub context_switches: i16,
}
layout!(ObjectMutex, 0x8, { owner: 0x0, waiters: 0x4, context_switches: 0x6 });

#[doc(alias = "KRecursiveLock")]
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct RecursiveLock {
    pub owner: u32,
    pub depth: u32,
}
layout!(RecursiveLock, 0x8, { owner: 0x0, depth: 0x4 });

#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct HandleDescriptor {
    pub info: u32,
    pub object: u32,
}
layout!(HandleDescriptor, 0x8, { info: 0x0, object: 0x4 });

impl HandleDescriptor {
    /// The handle that refers to this entry at `index` of a table.
    pub const fn handle(info: u32, index: u32) -> u32 {
        index | info << 16 >> 1
    }
}

#[doc(alias = "KProcessHandleTable")]
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct HandleTable {
    /// Null while [`Self::internal`] is large enough.
    pub entries: u32,
    pub capacity: i16,
    pub highest_count: i16,
    pub next_free: u32,
    pub total_used: i16,
    pub in_use: i16,
    pub mutex: ObjectMutex,
    pub internal: [HandleDescriptor; 40],
}
layout!(HandleTable, 0x158, { entries: 0x0, capacity: 0x4, mutex: 0x10, internal: 0x18 });

#[doc(alias = "KCodeSetMemDescriptor")]
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct Section {
    pub address: u32,
    pub page_count: u32,
    pub blocks: LinkedList,
}

#[doc(alias = "KCodeSet")]
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct CodeSet {
    pub object: AutoObject,
    pub text: Section,
    pub rodata: Section,
    pub data: Section,
    pub text_pages: u32,
    pub rodata_pages: u32,
    /// With the zeroed data.
    pub data_pages: u32,
    pub name: [u8; 8],
    pub unknown_58: [u16; 2],
    /// 64-bit value at an address that is only a multiple of four.
    pub title_id: [u32; 2],
}
layout!(CodeSet, 0x64, {
    text: 0x8, rodata: 0x1C, data: 0x30, text_pages: 0x44, name: 0x50, title_id: 0x5C,
});

#[doc(alias = "KServerSession")]
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct ServerSession {
    pub synchronization: SynchronizationObject,
    pub parent: u32,
    pub last_stolen_thread: u32,
    pub first_stolen_thread: u32,
    pub originating_thread: u32,
}
layout!(ServerSession, 0x24, { parent: 0x14 });

#[doc(alias = "KClientSession")]
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct ClientSession {
    pub synchronization: SynchronizationObject,
    pub parent: u32,
    pub status: u32,
    pub port: u32,
}
layout!(ClientSession, 0x20, { parent: 0x14, status: 0x18, port: 0x1C });

#[doc(alias = "KSession")]
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct Session {
    pub object: AutoObject,
    pub server: ServerSession,
    pub client: ClientSession,
}
layout!(Session, 0x4C, { server: 0x8, client: 0x2C });

#[doc(alias = "KUserBindableInterruptEvent")]
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct BindableInterruptEvent {
    pub event: InterruptEvent,
    pub interrupt: i32,
}

#[doc(alias = "KEvent")]
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct Event {
    pub synchronization: SynchronizationObject,
    pub interrupt_event: BindableInterruptEvent,
    pub is_signaled: u8,
    pub manual_clear: u8,
    pub reset_type: u8,
    pub _padding: u8,
    pub owner: u32,
}
layout!(Event, 0x28, { interrupt_event: 0x14, is_signaled: 0x20, owner: 0x24 });

#[doc(alias = "KSemaphore")]
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct Semaphore {
    pub synchronization: SynchronizationObject,
    pub interrupt_event: BindableInterruptEvent,
    pub count: u32,
    pub max_count: u32,
    pub owner: u32,
}
layout!(Semaphore, 0x2C, { count: 0x20, owner: 0x28 });

#[doc(alias = "KTimer")]
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct Timer {
    pub synchronization: SynchronizationObject,
    pub timed_event: TimedInterruptEvent,
    pub is_signaled: u8,
    pub reset_type: u8,
    pub _padding: [u8; 2],
    pub interval: [u32; 2],
    pub current: [u32; 2],
    pub owner: u32,
}
layout!(Timer, 0x3C, { interval: 0x28, owner: 0x38 });

#[doc(alias = "KMutex")]
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct Mutex {
    pub synchronization: SynchronizationObject,
    pub links: QueueLinks,
    pub thread_count: u32,
    pub locking_thread: u32,
    pub priority: u32,
    pub owner: u32,
}
layout!(Mutex, 0x2C, { locking_thread: 0x20, owner: 0x28 });

#[doc(alias = "KAddressArbiter")]
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct AddressArbiter {
    pub object: AutoObject,
    pub threads: QueueLinks,
    pub owner: u32,
}
layout!(AddressArbiter, 0x14, { owner: 0x10 });

#[doc(alias = "KSharedMemory")]
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct SharedMemory {
    pub object: AutoObject,
    pub blocks: LinkedList,
    pub owner: u32,
    pub owner_permissions: u32,
    pub other_permissions: u32,
    pub flags: [u8; 4],
    pub address: u32,
}
layout!(SharedMemory, 0x28, { owner: 0x14, address: 0x24 });

#[doc(alias = "KDebug")]
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct Debug {
    pub synchronization: SynchronizationObject,
    pub sendable_event: InterruptEvent,
    pub is_event_signaled: u8,
    pub debug_string_flag: u8,
    pub is_signaling_event: u8,
    pub is_paused: u8,
    pub event_type: u32,
    pub unknown_24: u32,
    pub locking_thread: u32,
    pub event_flags: u32,
    pub stop_point_type: u32,
    pub events: LinkedList,
    pub events_to_continue: LinkedList,
    pub owner: u32,
    pub debugged_thread: u32,
    pub continuing_thread: u32,
    pub continuing_core: u32,
    pub debugged_threads: LinkedList,
    pub process_threads: LinkedList,
    pub lock: RecursiveLock,
    pub breaking_thread: u32,
    pub state: [u8; 8],
    pub registers: u32,
    pub exception: u32,
    pub exception_count: u16,
    pub supervisor_call: u16,
    pub pending_events: u16,
    pub pending_exit_events: u16,
    pub debug_string: u32,
    pub debug_string_length: u32,
}
layout!(Debug, 0xA0, { event_type: 0x20, owner: 0x4C, registers: 0x88 });

#[doc(alias = "KObjectList")]
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct ObjectList {
    pub list: LinkedList,
    pub mutex: ObjectMutex,
    pub total_created: i16,
    pub _padding: i16,
    pub next_available: u32,
    pub storage: u32,
    pub storage_size: u32,
    pub object_size: u32,
}
layout!(ObjectList, 0x28, { list: 0x0, mutex: 0xC });

#[doc(alias = "KScheduler")]
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct Scheduler {
    pub event: InterruptEvent,
    pub switch_attempts: u32,
    pub switch_needed: u8,
    pub switch_started_in_interrupt: u8,
    #[doc(alias = "triggerCrossCoreInterrupt")]
    pub interrupt_other_cores: u8,
    pub reschedule_after_interrupt: u8,
    pub core: i16,
    pub thread_count: i16,
    pub high_priorities: u32,
    pub low_priorities: u32,
    pub scheduler_thread: u32,
    pub threads: QueueLinks,
    pub threads_by_priority: [QueueLinks; 64],
}
layout!(Scheduler, 0x228, {
    switch_needed: 0xC, interrupt_other_cores: 0xE, core: 0x10, threads_by_priority: 0x28,
});

/// What runs on a core.
#[doc(alias = "KCoreObjectContext")]
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct CoreContext {
    pub thread: u32,
    pub process: u32,
    pub scheduler: u32,
    pub interrupt_events: u32,
    pub last_faulting_thread: u32,
}

impl CoreContext {
    /// Address for the core that runs.
    #[doc(alias = "currentCoreContext")]
    pub const CURRENT: u32 = 0xFFFF_9000;
    /// Offset from the start of the memory of a core.
    pub const OFFSET: u32 = 0x8000;
    /// Size of the memory of a core, which starts with a gap for the stacks.
    #[doc(alias = "KCoreContext")]
    pub const STRIDE: u32 = 0x9000;
}

#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct InterruptData {
    pub event: u32,
    pub disable_upon_receipt: u8,
    pub is_disabled: u8,
    pub priority: u8,
    pub _padding: u8,
}
layout!(InterruptData, 0x8, { event: 0x0, priority: 0x6 });

/// Physical addresses and sizes of the memory regions.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct FcramLayout {
    pub application_address: u32,
    pub application_size: u32,
    pub system_address: u32,
    pub system_size: u32,
    pub base_address: u32,
    pub base_size: u32,
}
layout!(FcramLayout, 0x18, { application_size: 0x4, system_size: 0xC, base_size: 0x14 });

#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct RegionDescriptor {
    pub first_block: u32,
    pub last_block: u32,
    pub start: u32,
    pub size: u32,
}
layout!(RegionDescriptor, 0x10, { size: 0xC });

/// Allocator of the physical memory.
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct FcramDescriptor {
    pub application: RegionDescriptor,
    pub system: RegionDescriptor,
    pub base: RegionDescriptor,
    pub regions: u32,
    pub start: u32,
    pub page_count: u32,
    pub base_start: u32,
    pub kernel_usage: u32,
    pub unknown_44: u32,
    pub mutex: ObjectMutex,
}
layout!(FcramDescriptor, 0x50, { application: 0x0, system: 0x10, base: 0x20, regions: 0x30 });

/// Answer of `QueryMemory`.
#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub struct MemoryInfo {
    pub address: u32,
    pub size: u32,
    pub permissions: u32,
    pub state: u32,
    pub _padding: u32,
}
layout!(MemoryInfo, 0x14, { permissions: 0x8 });

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn owners() {
        let expected = [
            (class_token::EVENT, 0x24),
            (class_token::SEMAPHORE, 0x28),
            (class_token::TIMER, 0x38),
            (class_token::MUTEX, 0x28),
            (class_token::DEBUG, 0x4C),
            (class_token::THREAD, 0x80),
            (class_token::ADDRESS_ARBITER, 0x10),
            (class_token::SHARED_MEMORY, 0x14),
        ];
        for token in 0..=u8::MAX {
            let offset = expected
                .iter()
                .find(|entry| entry.0 == token)
                .map(|entry| entry.1);
            assert_eq!(owner_offset(token), offset);
        }
    }

    #[test]
    fn handle_has_index_and_low_half_of_info() {
        assert_eq!(HandleDescriptor::handle(0xABCD_0003, 5), 0x18005);
        assert_eq!(HandleDescriptor::handle(0x0000_FFFF, 0), 0x7FFF_8000);
    }
}
