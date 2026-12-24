// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! Typed access to the objects of the official kernel.
//!
//! An [`Object`] is only made from an address that the kernel has given out for an object of this
//! type. All unsafe code for objects builds on that, so the supervisor calls need little of their own.

use core::ffi::CStr;
use core::marker::PhantomData;
use core::mem;
use core::num::NonZeroU32;
use core::ptr;
use core::sync::atomic::{AtomicU32, Ordering::Relaxed};

use luma_k11::mmu::{self, FirstLevel, Mapping, Permissions};
use luma_k11::objects::{
    AutoObject, AutoObjectVtable, ClassToken, ClientSession, CodeSet, CoreContext, Debug,
    HandleDescriptor, HandleTable, MemoryInfo, ObjectMutex, Scheduler, ServerSession, Session,
    Thread, owner_offset,
};
use luma_k11::process::{MEMORY_OFFSET, ProcessFlags, ProcessLayout};
use luma_k11::result::ResultCode;

use crate::cpu;
use crate::kernel::{CONFIGURATION, call, kernel, version};
use crate::lock::MutexGuard;

/// Pseudo handles.
#[doc(alias = "CUR_THREAD_HANDLE")]
pub const CURRENT_THREAD: u32 = 0xFFFF_8000;
#[doc(alias = "CUR_PROCESS_HANDLE")]
pub const CURRENT_PROCESS: u32 = 0xFFFF_8001;

/// An object that the kernel keeps alive for `'a`.
pub struct Object<'a, T> {
    address: NonZeroU32,
    lifetime: PhantomData<&'a T>,
}

impl<T> Clone for Object<'_, T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for Object<'_, T> {}

impl<T> PartialEq for Object<'_, T> {
    fn eq(&self, other: &Self) -> bool {
        self.address == other.address
    }
}

/// Reads a field of an [`Object`].
macro_rules! field {
    ($object:expr, $($field:tt)+) => {{
        let object = $object.as_ptr();
        // SAFETY: the object is alive and has this type. The kernel may change it at any time.
        unsafe { (&raw const (*object).$($field)+).read_volatile() }
    }};
}
pub(crate) use field;

impl<'a, T> Object<'a, T> {
    /// Nothing if the address is null.
    ///
    /// # Safety
    ///
    /// An object of type `T` has to live there for `'a`.
    pub unsafe fn new(address: u32) -> Option<Self> {
        Some(Self {
            address: NonZeroU32::new(address)?,
            lifetime: PhantomData,
        })
    }

    pub fn address(self) -> u32 {
        self.address.get()
    }

    pub fn as_ptr(self) -> *mut T {
        ptr::with_exposed_provenance_mut(self.address.get() as usize)
    }

    /// The same address as another type.
    ///
    /// # Safety
    ///
    /// As for [`Self::new`].
    unsafe fn cast<U>(self) -> Object<'a, U> {
        Object {
            address: self.address,
            lifetime: PhantomData,
        }
    }

    /// Reads a value at an offset from the start of the object.
    ///
    /// # Safety
    ///
    /// The object has to have a value of this type there.
    unsafe fn read_at<U: Copy>(self, offset: u16) -> U {
        let pointer = self.as_ptr().cast::<U>();
        // SAFETY: forwarded to the caller.
        unsafe { pointer.byte_add(usize::from(offset)).read_volatile() }
    }
}

/// Objects that handles can refer to. They start with an [`AutoObject`].
///
/// # Safety
///
/// The type has to start with an [`AutoObject`], and `NAME` has to be the name of its class.
pub unsafe trait Class: 'static {
    const NAME: &'static CStr;
}

/// A process. [`ProcessLayout`] knows where its fields are.
#[doc(alias = "KProcess")]
pub struct Process(());

// SAFETY: name and layout are those of the kernel.
unsafe impl Class for Process {
    const NAME: &'static CStr = c"KProcess";
}
// SAFETY: as above.
unsafe impl Class for Thread {
    const NAME: &'static CStr = c"KThread";
}
// SAFETY: as above.
unsafe impl Class for Debug {
    const NAME: &'static CStr = c"KDebug";
}
// SAFETY: as above.
unsafe impl Class for ServerSession {
    const NAME: &'static CStr = c"KServerSession";
}
// SAFETY: as above.
unsafe impl Class for ClientSession {
    const NAME: &'static CStr = c"KClientSession";
}
// SAFETY: as above.
unsafe impl Class for Session {
    const NAME: &'static CStr = c"KSession";
}

impl<'a, T: Class> Object<'a, T> {
    pub fn as_auto_object(self) -> Object<'a, AutoObject> {
        // SAFETY: see `Class`.
        unsafe { self.cast() }
    }

    /// Keeps the object alive.
    pub fn to_reference(self) -> Reference<T> {
        // SAFETY: the object is alive. The reference makes sure that it stays so.
        unsafe {
            call::add_reference(self.as_auto_object().as_ptr());
            Reference(mem::transmute::<Object<'a, T>, Object<'static, T>>(self))
        }
    }
}

impl<'a> Object<'a, AutoObject> {
    /// # Safety
    ///
    /// The function in `field` has to have the type `F`.
    unsafe fn virtual_function<F: Copy>(self, field: usize) -> F {
        const { assert!(size_of::<F>() == size_of::<usize>()) };
        let vtable: *const u8 = ptr::with_exposed_provenance(field!(self, vtable) as usize);
        // SAFETY: every object has such a table.
        unsafe { vtable.add(field).cast::<F>().read_volatile() }
    }

    /// Name and token of the class. Not in the kernels before system version 9.0.
    pub fn class(self) -> ClassToken {
        type ClassTokenOf =
            unsafe extern "C" fn(*mut ClassToken, *mut AutoObject) -> *mut ClassToken;
        let mut token = ClassToken::default();
        // SAFETY: the function fills in the token of a living object.
        unsafe {
            let class: ClassTokenOf =
                self.virtual_function(mem::offset_of!(AutoObjectVtable, class_token));
            class(&mut token, self.as_ptr());
        }
        token
    }

    /// Address of the class name in the kernels before system version 9.0.
    fn old_class_name(self) -> u32 {
        type ClassName = unsafe extern "C" fn(*mut AutoObject) -> u32;
        // SAFETY: the function only returns a constant.
        unsafe {
            let name: ClassName =
                self.virtual_function(mem::offset_of!(AutoObjectVtable, class_name));
            name(self.as_ptr())
        }
    }

    #[doc(alias = "classNameOfAutoObject")]
    pub fn class_name(self) -> Option<&'static CStr> {
        let name = if version().minor() >= 46 {
            self.class().name
        } else {
            self.old_class_name()
        };
        // SAFETY: the names are constants in the kernel.
        (name != 0).then(|| unsafe { CStr::from_ptr(ptr::with_exposed_provenance(name as usize)) })
    }

    /// The object as a `T`, if that is its class.
    pub fn downcast<T: Class>(self) -> Option<Object<'a, T>> {
        let is_class = self.class_name() == Some(T::NAME);
        // SAFETY: the class has just been checked.
        is_class.then(|| unsafe { self.cast() })
    }

    /// The process that has made the object, for classes that remember it.
    pub fn owner(self) -> Option<Object<'a, Process>> {
        let offset = owner_offset(self.class().flags)?;
        // SAFETY: objects of this class have a pointer to a process there. A process lives as long
        // as something belongs to it.
        unsafe { Object::new(self.read_at(offset as u16)) }
    }
}

/// Keeps an object alive until it goes away itself.
pub struct Reference<T: Class>(Object<'static, T>);

impl<T: Class> Reference<T> {
    pub fn get(&self) -> Object<'_, T> {
        self.0
    }
}

impl<T: Class> Drop for Reference<T> {
    fn drop(&mut self) {
        release(self.0.as_auto_object());
    }
}

/// Keeps an object of any class alive until it goes away itself.
pub struct AnyReference(Object<'static, AutoObject>);

impl AnyReference {
    pub fn get(&self) -> Object<'_, AutoObject> {
        self.0
    }

    /// Never gives the object back. Returns its address.
    pub fn leak(self) -> u32 {
        let address = self.0.address();
        mem::forget(self);
        address
    }
}

impl<T: Class> From<Reference<T>> for AnyReference {
    fn from(reference: Reference<T>) -> Self {
        let object = reference.0.as_auto_object();
        mem::forget(reference);
        Self(object)
    }
}

impl Drop for AnyReference {
    fn drop(&mut self) {
        release(self.0);
    }
}

fn release(object: Object<'_, AutoObject>) {
    type Decrement = unsafe extern "C" fn(*mut AutoObject) -> u32;
    // SAFETY: the caller owns a reference and gives it up.
    unsafe {
        let decrement: Decrement =
            object.virtual_function(mem::offset_of!(AutoObjectVtable, decrement_reference_count));
        decrement(object.as_ptr());
    }
}

/// The thread that runs, and its process.
///
/// Objects that come from here cannot leave the function that asks for them, so the thread runs all
/// the time and keeps them alive.
pub struct Caller(PhantomData<*const ()>);

impl Caller {
    pub const fn new() -> Self {
        Self(PhantomData)
    }

    /// # Safety
    ///
    /// The field at `offset` of [`CoreContext`] has to point to a `T`.
    unsafe fn context<T>(&self, offset: usize) -> Option<Object<'_, T>> {
        let field: *const u32 =
            ptr::with_exposed_provenance(CoreContext::CURRENT as usize + offset);
        // SAFETY: the structure is always mapped, and the kernel keeps the pointers valid.
        unsafe { Object::new(field.read_volatile()) }
    }

    /// Nothing in threads of the kernel.
    #[doc(alias = "currentProcess")]
    pub fn try_process(&self) -> Option<Object<'_, Process>> {
        // SAFETY: the field has this type.
        unsafe { self.context(mem::offset_of!(CoreContext, process)) }
    }

    pub fn try_thread(&self) -> Option<Object<'_, Thread>> {
        // SAFETY: the field has this type.
        unsafe { self.context(mem::offset_of!(CoreContext, thread)) }
    }

    /// The process that makes a supervisor call.
    pub fn process(&self) -> Object<'_, Process> {
        self.try_process().unwrap_or_else(|| cpu::abort())
    }

    /// The thread that makes a supervisor call.
    #[doc(alias = "currentThread")]
    pub fn thread(&self) -> Object<'_, Thread> {
        self.try_thread().unwrap_or_else(|| cpu::abort())
    }

    #[doc(alias = "currentScheduler")]
    pub fn scheduler(&self) -> Object<'_, Scheduler> {
        // SAFETY: the field has this type.
        unsafe { self.context(mem::offset_of!(CoreContext, scheduler)) }
            .unwrap_or_else(|| cpu::abort())
    }

    /// Start of the IPC command buffer of the thread. The program can change it at any time.
    pub fn command_buffer(&self) -> &[AtomicU32; 64] {
        let buffer = self.thread().local_storage().wrapping_add(0x80);
        let buffer: *const [AtomicU32; 64] = ptr::with_exposed_provenance(buffer as usize);
        // SAFETY: the kernel maps the local storage of a thread for as long as it runs.
        unsafe { &*buffer }
    }

    /// The process of a handle, which can be the pseudo handle.
    pub fn process_by_handle(&self, handle: u32) -> Result<Reference<Process>, ResultCode> {
        if handle == CURRENT_PROCESS {
            return Ok(self.process().to_reference());
        }
        self.process()
            .handle_table()
            .process(handle)
            .ok_or(ResultCode::INVALID_HANDLE)
    }

    #[doc(alias = "createHandleForThisProcess")]
    pub fn create_handle(&self, object: Object<'_, AutoObject>) -> Result<u32, ResultCode> {
        self.process().handle_table().create_handle(object)
    }
}

/// The context of core `core`, which may change at any time.
fn other_core(core: u32) -> *const CoreContext {
    let address = kernel().cores + core * CoreContext::STRIDE + CoreContext::OFFSET;
    ptr::with_exposed_provenance(address as usize)
}

impl<'a> Object<'a, Thread> {
    #[doc(alias = "threadLocalStorage")]
    pub fn local_storage(self) -> u32 {
        field!(self, local_storage)
    }

    pub fn owner(self) -> Option<Object<'a, Process>> {
        let owner = field!(self, owner);
        // SAFETY: a thread keeps its process alive.
        unsafe { Object::new(owner) }
    }

    pub fn scheduling_mask(self) -> u8 {
        field!(self, scheduling_mask)
    }

    /// The caller has to hold the critical section.
    pub fn set_scheduling_mask(self, mask: u8) {
        // SAFETY: the thread is alive. The mask can have any value.
        unsafe { (&raw mut (*self.as_ptr()).scheduling_mask).write_volatile(mask) };
    }

    /// Whether the thread runs on its core at this moment.
    pub fn is_running(self) -> bool {
        let core = other_core(field!(self, core));
        // SAFETY: the number of the core is valid.
        unsafe { (&raw const (*core).thread).read_volatile() == self.address() }
    }

    /// Scheduler of the core of the thread.
    pub fn scheduler(self) -> Option<Object<'static, Scheduler>> {
        let core = other_core(field!(self, core));
        // SAFETY: as above. Schedulers never go away.
        unsafe { Object::new((&raw const (*core).scheduler).read_volatile()) }
    }
}

impl<'a> Object<'a, Scheduler> {
    #[doc(alias = "triggerCrossCoreInterrupt")]
    pub fn set_interrupt_other_cores(self, value: bool) {
        // SAFETY: the scheduler is alive.
        unsafe {
            (&raw mut (*self.as_ptr()).interrupt_other_cores).write_volatile(value.into());
        }
    }
}

impl<'a> Object<'a, ServerSession> {
    pub fn parent(self) -> Option<Object<'a, Session>> {
        let parent = field!(self, parent);
        // SAFETY: the server side is a part of the session.
        unsafe { Object::new(parent) }
    }
}

impl<'a> Object<'a, ClientSession> {
    pub fn parent(self) -> Option<Object<'a, Session>> {
        let parent = field!(self, parent);
        // SAFETY: the client side is a part of the session.
        unsafe { Object::new(parent) }
    }
}

impl<'a> Object<'a, HandleTable> {
    #[doc(alias = "KProcessHandleTable__ToKAutoObject")]
    pub fn object(self, handle: u32) -> Option<AnyReference> {
        // SAFETY: the table is alive. The function gives a reference to the object.
        unsafe { Object::new(call::object_by_handle(self.as_ptr(), handle)).map(AnyReference) }
    }

    #[doc(alias = "KProcessHandleTable__ToKProcess")]
    pub fn process(self, handle: u32) -> Option<Reference<Process>> {
        // SAFETY: as above.
        unsafe { Object::new(call::process_by_handle(self.as_ptr(), handle)).map(Reference) }
    }

    #[doc(alias = "KProcessHandleTable__ToKThread")]
    pub fn thread(self, handle: u32) -> Option<Reference<Thread>> {
        // SAFETY: as above.
        unsafe { Object::new(call::thread_by_handle(self.as_ptr(), handle)).map(Reference) }
    }

    /// Writes the new handle to `output`.
    ///
    /// # Safety
    ///
    /// `output` has to be writable.
    #[doc(alias = "createHandleForProcess")]
    pub unsafe fn create_handle_at(
        self,
        object: Object<'_, AutoObject>,
        output: *mut u32,
    ) -> ResultCode {
        let token = if version().minor() >= 46 {
            object.class().flags
        } else {
            object.old_class_name() as u8
        };
        // SAFETY: table and object are alive, the rest is forwarded to the caller.
        unsafe { call::create_handle(self.as_ptr(), output, object.as_ptr(), token) }
    }

    pub fn create_handle(self, object: Object<'_, AutoObject>) -> Result<u32, ResultCode> {
        let mut handle = 0;
        // SAFETY: the variable is writable.
        match unsafe { self.create_handle_at(object, &mut handle) } {
            ResultCode::SUCCESS => Ok(handle),
            error => Err(error),
        }
    }

    /// The open handles and their objects.
    pub fn entries(self) -> impl Iterator<Item = (u32, Object<'a, AutoObject>)> {
        let entries = match field!(self, entries) {
            0 => self.address() + mem::offset_of!(HandleTable, internal) as u32,
            entries => entries,
        };
        let entry: *const HandleDescriptor = ptr::with_exposed_provenance(entries as usize);
        (0..i32::from(field!(self, capacity)) as u32).filter_map(move |index| {
            // SAFETY: the table has as many entries. The caller has to live with handles that are
            // closed at the same time, as the kernel does not say who may look at the table.
            let entry = unsafe { entry.add(index as usize).read_volatile() };
            let handle = HandleDescriptor::handle(entry.info, index);
            // SAFETY: the handle keeps the object alive.
            unsafe { Object::new(entry.object) }.map(|object| (handle, object))
        })
    }
}

impl<'a> Object<'a, Process> {
    fn layout() -> &'static ProcessLayout {
        &CONFIGURATION.get().process
    }

    fn word(self, offset: u16) -> u32 {
        // SAFETY: the offsets in the layout are those of words.
        unsafe { self.read_at(offset) }
    }

    fn atomic(self, offset: u16) -> &'a AtomicU32 {
        let pointer = self.as_ptr().cast::<u32>();
        // SAFETY: only the extension uses the words that this is used for.
        unsafe { AtomicU32::from_ptr(pointer.byte_add(usize::from(offset))) }
    }

    #[doc(alias = "idOfProcess")]
    pub fn id(self) -> u32 {
        self.word(Self::layout().id)
    }

    #[doc(alias = "flagsOfProcess")]
    pub fn kernel_flags(self) -> u32 {
        self.word(Self::layout().kernel_flags)
    }

    #[doc(alias = "debugOfProcess")]
    pub fn is_debugged(self) -> bool {
        self.word(Self::layout().debug) != 0
    }

    #[doc(alias = "codeSetOfProcess")]
    pub fn try_code_set(self) -> Option<Object<'a, CodeSet>> {
        // SAFETY: a process keeps its code set alive.
        unsafe { Object::new(self.word(Self::layout().code_set)) }
    }

    pub fn code_set(self) -> Object<'a, CodeSet> {
        self.try_code_set().unwrap_or_else(|| cpu::abort())
    }

    pub fn main_thread(self) -> Option<Object<'a, Thread>> {
        // SAFETY: a process keeps its main thread alive.
        unsafe { Object::new(self.word(Self::layout().main_thread)) }
    }

    #[doc(alias = "handleTableOfProcess")]
    pub fn handle_table(self) -> Object<'a, HandleTable> {
        let address = self
            .address
            .saturating_add(Self::layout().handle_table.into());
        Object {
            address,
            lifetime: PhantomData,
        }
    }

    #[doc(alias = "hwInfoOfProcess")]
    pub fn memory(self) -> ProcessMemory<'a> {
        ProcessMemory(self)
    }

    pub fn context_id(self) -> u8 {
        // SAFETY: the context ID is a byte.
        unsafe { self.read_at(Self::layout().context_id) }
    }

    pub fn translation_table_base(self) -> u32 {
        self.word(Self::layout().translation_table_base)
    }

    pub fn flags(self) -> ProcessFlags {
        ProcessFlags::from_bits_retain(self.atomic(Self::layout().flags).load(Relaxed))
    }

    pub fn insert_flags(self, flags: ProcessFlags) {
        self.atomic(Self::layout().flags)
            .fetch_or(flags.bits(), Relaxed);
    }

    pub fn remove_flags(self, flags: ProcessFlags) {
        self.atomic(Self::layout().flags)
            .fetch_and(!flags.bits(), Relaxed);
    }

    /// Handle for the event that tells about changes of the memory layout, or zero.
    pub fn memory_change_event(self) -> &'a AtomicU32 {
        self.atomic(Self::layout().memory_change_event)
    }
}

/// The address space of a process.
#[doc(alias = "KProcessHwInfo")]
#[derive(Clone, Copy)]
pub struct ProcessMemory<'a>(Object<'a, Process>);

impl<'a> ProcessMemory<'a> {
    /// The process that has the address space at `address`.
    ///
    /// # Safety
    ///
    /// It has to live for `'a`.
    pub unsafe fn process_of(address: u32) -> Option<Object<'a, Process>> {
        // SAFETY: forwarded to the caller.
        unsafe { Object::new(address.wrapping_sub(MEMORY_OFFSET)) }
    }

    /// What the functions of the kernel take.
    pub fn address(self) -> u32 {
        self.0.address() + MEMORY_OFFSET
    }

    pub fn mmu_table_size(self) -> u32 {
        self.0.word(Object::layout().mmu_table_size)
    }

    /// Kernel address of the MMU table of the first level.
    pub fn mmu_table(self) -> u32 {
        self.0.word(Object::layout().mmu_table)
    }

    fn lock(self) -> MutexGuard<'a> {
        // SAFETY: the mutex is the first field.
        let mutex = unsafe { Object::<ObjectMutex>::new(self.address()) };
        MutexGuard::new(mutex.unwrap_or_else(|| cpu::abort()))
    }

    /// Entry `index` of an MMU table.
    fn table_entry(table: u32, index: u32) -> *mut u32 {
        ptr::with_exposed_provenance_mut((table + 4 * index) as usize)
    }

    /// Kernel address of an MMU table of the second level.
    const fn second_level_table(physical: u32) -> u32 {
        physical.wrapping_sub(0x4000_0000)
    }

    fn mapping(self, address: u32) -> Option<Mapping> {
        let _guard = self.lock();
        let table = self.mmu_table();
        // SAFETY: the table belongs to the process and does not change while the mutex is locked.
        let read = |entry: *mut u32| unsafe { entry.read_volatile() };
        mmu::find(
            address,
            |index| read(Self::table_entry(table, index)),
            |physical, index| read(Self::table_entry(Self::second_level_table(physical), index)),
        )
    }

    /// Zero if nothing is mapped at the address.
    #[doc(alias = "KProcessHwInfo__GetPAFromVA")]
    pub fn physical_address(self, address: u32) -> u32 {
        self.mapping(address)
            .map_or(0, |mapping| mapping.physical_address(address))
    }

    #[doc(alias = "KProcessHwInfo__GetAddressUserPerm")]
    pub fn user_permissions(self, address: u32) -> Permissions {
        self.mapping(address)
            .map_or(Permissions::empty(), Mapping::user_permissions)
    }

    /// Permissions as the kernel keeps them for the block of memory.
    #[doc(alias = "KProcessHwInfo__QueryMemory")]
    pub fn query(self, address: u32) -> Option<Permissions> {
        let mut info = MemoryInfo::default();
        let mut page_info = 0;
        // SAFETY: the process is alive, and the kernel fills in both variables.
        let result =
            unsafe { call::query_memory(self.address(), &mut info, &mut page_info, address) };
        (result == ResultCode::SUCCESS).then_some(Permissions::from_bits_truncate(info.permissions))
    }

    /// Makes everything readable, writable and executable.
    #[doc(alias = "KProcessHwInfo__SetMMUTableToRWX")]
    pub fn allow_all_access(self) {
        let _guard = self.lock();
        for index in 0..mmu::USER_ENTRIES {
            let entry = Self::table_entry(self.mmu_table(), index);
            // SAFETY: the table belongs to the process and does not change while the mutex is
            // locked.
            match FirstLevel::new(unsafe { entry.read_volatile() }) {
                Some(FirstLevel::Table(physical)) => {
                    Self::allow_all_access_to_pages(Self::second_level_table(physical));
                }
                Some(FirstLevel::Mapping(mapping)) => {
                    // SAFETY: as above. The new entry maps the same memory.
                    unsafe { entry.write_volatile(mapping.with_all_access()) };
                }
                None => {}
            }
        }
    }

    fn allow_all_access_to_pages(table: u32) {
        for index in 0..mmu::SECOND_LEVEL_ENTRIES {
            let entry = Self::table_entry(table, index);
            // SAFETY: as in the function above.
            unsafe {
                if let Some(mapping) = Mapping::second_level(entry.read_volatile()) {
                    entry.write_volatile(mapping.with_all_access());
                }
            }
        }
    }
}
