// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2020 Aurora Wright, TuxSH
//! Locks of the official kernel.

use core::cell::{Cell, UnsafeCell};
use core::marker::PhantomData;
use core::ptr;
use core::sync::atomic::{AtomicI16, AtomicU32, Ordering};

use luma_k11::objects::{CoreContext, ObjectMutex, RecursiveLock};

use crate::cpu;
use crate::kernel::{call, kernel};
use crate::object::Object;

/// Holds a lock until it goes away.
pub struct Guard<'a> {
    lock: *mut RecursiveLock,
    lifetime: PhantomData<&'a RecursiveLock>,
}

impl Guard<'_> {
    /// # Safety
    ///
    /// The lock has to stay valid for the lifetime of the guard.
    unsafe fn new(lock: *mut RecursiveLock) -> Self {
        // SAFETY: forwarded to the caller.
        unsafe { call::lock(lock) };
        Self {
            lock,
            lifetime: PhantomData,
        }
    }
}

impl Drop for Guard<'_> {
    fn drop(&mut self) {
        // SAFETY: `new` has locked it.
        unsafe { call::unlock(self.lock) };
    }
}

/// Proof that this thread holds the lock of the scheduler and the lists of objects.
#[doc(alias = "criticalSectionLock")]
pub struct CriticalSection {
    _guard: Guard<'static>,
}

impl CriticalSection {
    pub fn enter() -> Self {
        let lock = ptr::with_exposed_provenance_mut(kernel().symbols.critical_section as usize);
        Self {
            // SAFETY: the lock belongs to the kernel and never goes away.
            _guard: unsafe { Guard::new(lock) },
        }
    }
}

/// A lock of the extension.
#[repr(transparent)]
pub struct OwnLock(UnsafeCell<RecursiveLock>);

// SAFETY: only the kernel uses the fields, and it is made for several threads.
unsafe impl Sync for OwnLock {}

impl OwnLock {
    pub const fn new() -> Self {
        Self(UnsafeCell::new(RecursiveLock { owner: 0, depth: 0 }))
    }

    pub fn lock(&self) -> Guard<'_> {
        // SAFETY: the guard borrows the lock.
        unsafe { Guard::new(self.0.get()) }
    }
}

/// Data behind a lock of its own. The critical section is locked around it.
pub struct Locked<T> {
    lock: OwnLock,
    is_used: Cell<bool>,
    value: UnsafeCell<T>,
}

// SAFETY: only the thread that holds the lock gets to the other fields.
unsafe impl<T: Send> Sync for Locked<T> {}

impl<T> Locked<T> {
    pub const fn new(value: T) -> Self {
        Self {
            lock: OwnLock::new(),
            is_used: Cell::new(false),
            value: UnsafeCell::new(value),
        }
    }

    /// Gives `action` the data. It must not ask for the same data again.
    pub fn with<R>(&self, action: impl FnOnce(&mut T) -> R) -> R {
        let _section = CriticalSection::enter();
        let _guard = self.lock.lock();
        // The kernel lets the same thread take the lock twice.
        if self.is_used.replace(true) {
            cpu::abort();
        }
        // SAFETY: this thread holds the lock and has not come here before.
        let result = action(unsafe { &mut *self.value.get() });
        self.is_used.set(false);
        result
    }
}

/// Holds a mutex inside of an object until it goes away.
#[doc(alias("KObjectMutex__Acquire", "KObjectMutex__Release"))]
pub struct MutexGuard<'a>(Object<'a, ObjectMutex>);

impl<'a> MutexGuard<'a> {
    pub fn new(mutex: Object<'a, ObjectMutex>) -> Self {
        let guard = Self(mutex);
        let thread: *const u32 = ptr::with_exposed_provenance(CoreContext::CURRENT as usize);
        // SAFETY: the kernel keeps the thread of this core there.
        let thread = unsafe { thread.read_volatile() };
        let owner = guard.owner();
        if owner
            .compare_exchange(0, thread, Ordering::Acquire, Ordering::Relaxed)
            .is_err()
        {
            // SAFETY: the mutex is alive.
            unsafe { call::wait_for_mutex(mutex.as_ptr()) };
        }
        guard
    }

    fn owner(&self) -> &AtomicU32 {
        // SAFETY: the mutex is alive, and the kernel changes the field with exclusive access.
        unsafe { AtomicU32::from_ptr(&raw mut (*self.0.as_ptr()).owner) }
    }
}

impl Drop for MutexGuard<'_> {
    fn drop(&mut self) {
        self.owner().store(0, Ordering::Release);
        // SAFETY: the mutex is alive.
        let waiters = unsafe { AtomicI16::from_ptr(&raw mut (*self.0.as_ptr()).waiters) };
        if waiters.load(Ordering::Relaxed) > 0 {
            // SAFETY: the mutex is alive.
            unsafe { call::wake_mutex_waiters(self.0.as_ptr()) };
        }
    }
}
