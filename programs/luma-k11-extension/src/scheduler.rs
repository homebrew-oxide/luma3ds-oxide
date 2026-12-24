// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! Stops threads and lets them go on.

use core::iter;
use core::ptr;

use luma_abi::svc::RosalinaState;
use luma_k11::objects::{CodeSet, LinkedList, LinkedListNode, ObjectMutex, Thread};
use luma_k11::thread::{is_in_group, is_terminating, lock_bit};

use crate::cpu;
use crate::kernel::{call, kernel};
use crate::lock::CriticalSection;
use crate::object::{Caller, Object, field};

/// All threads of all processes.
pub fn threads(_section: &CriticalSection) -> impl Iterator<Item = Object<'_, Thread>> {
    let list = kernel().symbols.threads;
    let end = list + core::mem::offset_of!(LinkedList, first) as u32;
    let mut next = {
        let list: *const LinkedList = ptr::with_exposed_provenance(list as usize);
        // SAFETY: the list belongs to the kernel and does not change in a critical section.
        unsafe { (&raw const (*list).first).read_volatile() }
    };
    iter::from_fn(move || {
        if next == end {
            return None;
        }
        let node: *const LinkedListNode = ptr::with_exposed_provenance(next as usize);
        // SAFETY: as above.
        let node = unsafe { node.read_volatile() };
        next = node.next;
        // SAFETY: the list only has living threads.
        unsafe { Object::new(node.item) }
    })
}

/// Sets or clears one of [`lock_bit`]. The state and the other reasons to stop stay as they are.
#[doc(alias = "rosalinaRescheduleThread")]
fn set_locked(thread: Object<'_, Thread>, bit: u8, is_locked: bool) {
    let _section = CriticalSection::enter();
    let old = thread.scheduling_mask();
    let new = if is_locked { old | bit } else { old & !bit };
    if new != old {
        thread.set_scheduling_mask(new);
        let caller = Caller::new();
        // SAFETY: both objects are alive.
        unsafe { call::adjust_thread(caller.scheduler().as_ptr(), thread.as_ptr(), old.into()) };
    }
}

/// Stops a thread unless it holds the mutex that all waiting threads need.
#[doc(alias = "rosalinaLockThread")]
fn lock_thread(thread: Object<'_, Thread>, bit: u8) {
    // SAFETY: the mutex belongs to the kernel.
    let mutex = unsafe { Object::<ObjectMutex>::new(kernel().symbols.synchronization_mutex) };
    if mutex.is_none_or(|mutex| field!(mutex, owner) != thread.address()) {
        set_locked(thread, bit, true);
    }
}

/// Stops the threads that `filter` picks, on all cores.
#[doc(alias = "rosalinaLockThreads")]
pub fn lock_threads(bit: u8, filter: impl Fn(Object<'_, Thread>) -> bool) {
    let section = CriticalSection::enter();
    let mut has_running = false;
    for thread in threads(&section).filter(|thread| filter(*thread)) {
        if thread.is_running() {
            has_running = true;
        } else {
            lock_thread(thread, bit);
        }
    }
    if !has_running {
        return;
    }

    let caller = Caller::new();
    for thread in threads(&section).filter(|thread| filter(*thread)) {
        if thread.scheduling_mask() & bit != 0 {
            continue;
        }
        lock_thread(thread, bit);
        if field!(thread, core) != cpu::core() {
            cpu::without_interrupts(|| {
                if let Some(scheduler) = thread.scheduler() {
                    scheduler.set_interrupt_other_cores(true);
                }
                caller.scheduler().set_interrupt_other_cores(true);
            });
        }
    }
    interrupt_other_schedulers(&caller);
}

/// Has the other cores choose their threads again.
#[doc(alias = "KScheduler__TriggerCrossCoreInterrupt")]
fn interrupt_other_schedulers(caller: &Caller) {
    const RESCHEDULE: u32 = 8;
    let scheduler = caller.scheduler();
    scheduler.set_interrupt_other_cores(false);
    let own_core = i32::from(field!(scheduler, core)) as u32;
    for core in (0..kernel().core_count).filter(|core| *core != own_core) {
        cpu::interrupt_cores(RESCHEDULE, 1 << core, false);
    }
}

/// Lets the threads that `filter` picks go on, as far as `bit` has stopped them.
#[doc(alias = "rosalinaUnlockThreads")]
pub fn unlock_threads(bit: u8, filter: impl Fn(Object<'_, Thread>) -> bool) {
    let section = CriticalSection::enter();
    for thread in threads(&section) {
        let mask = thread.scheduling_mask();
        if !is_terminating(mask) && mask & bit != 0 && filter(thread) {
            set_locked(thread, bit, false);
        }
    }
}

/// Whether Rosalina stops a thread with these groups.
fn is_locked_by_rosalina(thread: Object<'_, Thread>, groups: RosalinaState) -> bool {
    thread.owner().is_some_and(|process| {
        process.id() >= kernel().built_in_modules
            && is_in_group(title_id(process.code_set()), groups)
    })
}

pub fn title_id(code_set: Object<'_, CodeSet>) -> u64 {
    let [low, high] = field!(code_set, title_id);
    u64::from(high) << 32 | u64::from(low)
}

/// Stops one group of threads for Rosalina, or lets it go on.
pub fn set_group_locked(group: RosalinaState, is_locked: bool) {
    let filter = |thread: Object<'_, Thread>| is_locked_by_rosalina(thread, group);
    if is_locked {
        lock_threads(lock_bit::ROSALINA, filter);
    } else {
        unlock_threads(lock_bit::ROSALINA, filter);
    }
}

/// Stops the current thread if it is new in a group that Rosalina has stopped.
pub fn lock_current_thread(groups: RosalinaState) {
    let caller = Caller::new();
    let thread = caller.thread();
    if field!(thread, shall_terminate) == 0 && is_locked_by_rosalina(thread, groups) {
        set_locked(thread, lock_bit::ROSALINA, true);
    }
}

/// Replaces `KThread::DebugReschedule`, which forgets the other reasons to stop.
#[doc(alias = "KThread__DebugReschedule")]
pub extern "C" fn debug_reschedule(thread: u32, is_locked: bool) {
    // SAFETY: the kernel calls this with a living thread.
    if let Some(thread) = unsafe { Object::new(thread) } {
        set_locked(thread, lock_bit::DEBUG, is_locked);
    }
}
