// SPDX-License-Identifier: MIT OR GPL-2.0-or-later
// Copyright (C) 2016-2020 Aurora Wright, TuxSH
//! Waits for events of the debugged processes.

use core::mem;
use core::sync::atomic::Ordering::SeqCst;
use core::time::Duration;

use ctru_sys::RawHandle;

use crate::PROCESSES;
use crate::context::{Flags, State, Watch};
use crate::events::Outcome;
use crate::platform::Platform;
use crate::server::Server;

/// Index of the event that tells about changes.
const UPDATED: usize = 2;
/// How many objects there are that do not belong to a process.
const FIXED: usize = 3;

impl<P: Platform> Server<P> {
    /// Reports what happens to the processes, until the server stops.
    #[doc(alias = "GDB_RunMonitor")]
    pub fn monitor(&self, platform: &P) {
        let Some(events) = self.events.get() else {
            return;
        };
        self.is_monitored.store(true, SeqCst);
        while !self.should_exit(platform) {
            let mut objects = [RawHandle(0); FIXED + PROCESSES];
            objects[..FIXED].copy_from_slice(&[
                platform.termination(),
                P::raw(&events.stop),
                P::raw(&events.updated),
            ]);
            let mut watched = [0; PROCESSES];
            let mut count = 0;
            for (index, context) in self.contexts.iter().enumerate() {
                let mut context = context.lock();
                if context.watch == Watch::Stopped && mem::take(&mut context.is_continued) {
                    context.watch = Watch::Running;
                }
                if context.watch != Watch::Running {
                    continue;
                }
                if let Some(debug) = &context.debug {
                    objects[FIXED + count] = P::raw(debug);
                    watched[count] = index;
                    count += 1;
                }
            }
            match platform.wait(&objects[..FIXED + count], None) {
                Some(UPDATED) => platform.signal(&events.received),
                Some(index @ FIXED..) => self.report(platform, watched[index - FIXED]),
                _ => {}
            }
        }
        self.is_monitored.store(false, SeqCst);
        platform.signal(&events.received);
        // The other thread may wait for a client that does not read.
        self.disconnect(platform);
        self.release(platform);
    }

    /// Handles an event of the process with this context.
    fn report(&self, platform: &P, index: usize) {
        let mut context = self.contexts[index].lock();
        let mut session = self.session(platform, &mut context);
        if matches!(session.state, State::Disconnected | State::Detaching) {
            session.watch = Watch::Nothing;
        }
        if session.watch != Watch::Running {
            return;
        }
        match session.handle_event() {
            Outcome::Continued | Outcome::Nothing => {}
            Outcome::Stopped => session.watch = Watch::Stopped,
            Outcome::Ended => {
                while session.handle_event() != Outcome::Nothing {
                    platform.sleep(Duration::from_millis(1));
                }
                session.watch = Watch::Nothing;
                if session.flags.contains(Flags::EXTENDED_REMOTE) {
                    session.state = State::Detaching;
                    session.detach();
                    session.flags &= Flags::CONNECTION;
                }
            }
        }
    }
}
