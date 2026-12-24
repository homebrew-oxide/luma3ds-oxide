// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2020 Aurora Wright, TuxSH
//! Remembers which service or port the sessions belong to.
//!
//! Known sessions get a table of virtual functions of the extension, whose destructor forgets them.

use core::ptr;
use core::sync::atomic::{AtomicU32, Ordering::Relaxed};

use luma_k11::objects::{AutoObjectVtable, Session};
use luma_k11::session::{ServiceName, SessionInfo, SessionTable};

use crate::lock::Locked;
use crate::object::{Object, field};

static SESSIONS: Locked<SessionTable> = Locked::new(SessionTable::new());

const DESTRUCTOR: usize = core::mem::offset_of!(AutoObjectVtable, destructor) / 4;

/// Copy of the table of the kernel with another destructor. Longer than the known functions.
static VTABLE: [AtomicU32; 16] = [const { AtomicU32::new(0) }; 16];
static ORIGINAL_DESTRUCTOR: AtomicU32 = AtomicU32::new(0);

fn vtable_address() -> u32 {
    VTABLE.as_ptr().expose_provenance() as u32
}

/// Whether the session at `address` still has the table of the extension.
fn is_known(info: &SessionInfo) -> bool {
    let vtable: *const u32 = ptr::with_exposed_provenance(info.session as usize);
    // SAFETY: the memory for sessions never goes away.
    unsafe { vtable.read_volatile() == vtable_address() }
}

#[doc(alias = "SessionInfo_Lookup")]
pub fn info_of(session: u32) -> Option<SessionInfo> {
    SESSIONS.with(|sessions| sessions.closest(session).filter(is_known))
}

#[doc(alias = "SessionInfo_FindFirst")]
pub fn first_of(name: ServiceName) -> Option<SessionInfo> {
    SESSIONS.with(|sessions| sessions.first_of(name).filter(is_known))
}

/// Address of the client side of a session that [`first_of`] has found.
pub fn client_of(info: &SessionInfo) -> u32 {
    info.session + core::mem::offset_of!(Session, client) as u32
}

#[doc(alias = "SessionInfo_Add")]
pub fn remember(session: Object<'_, Session>, name: ServiceName) {
    {
        let _reference = session.to_reference();
        replace_vtable(session);
    }
    SESSIONS.with(|sessions| sessions.insert(session.address(), name));
}

#[doc(alias = "SessionInfo_ChangeVtable")]
fn replace_vtable(session: Object<'_, Session>) {
    if VTABLE[DESTRUCTOR].load(Relaxed) == 0 {
        let original = field!(session, object.vtable);
        let original: *const u32 = ptr::with_exposed_provenance(original as usize);
        for (index, function) in VTABLE.iter().enumerate() {
            // SAFETY: the table is in the constants of the kernel, which go on behind it.
            let mut address = unsafe { original.add(index).read_volatile() };
            if index == DESTRUCTOR {
                ORIGINAL_DESTRUCTOR.store(address, Relaxed);
                address = (destroy as *const ()).expose_provenance() as u32;
            }
            function.store(address, Relaxed);
        }
    }
    // SAFETY: the session is alive, and the new table has the same functions.
    unsafe { (&raw mut (*session.as_ptr()).object.vtable).write_volatile(vtable_address()) };
}

#[doc(alias = "KSession__dtor_hook")]
extern "C" fn destroy(session: u32) {
    let original = ORIGINAL_DESTRUCTOR.load(Relaxed) as usize;
    // SAFETY: this is the destructor that the session had, called by the kernel for this session.
    unsafe {
        let original: unsafe extern "C" fn(u32) = core::mem::transmute(original);
        original(session);
    }
    SESSIONS.with(|sessions| sessions.remove(session));
}
