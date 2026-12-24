// SPDX-License-Identifier: MIT
//! The module in the simulated world.

use luma_pxi_core::{
    CommandBuffer, Kernel, SRV11, Sender, Shared, State, handle_srv11, receive, run_main,
    run_receiver, run_srv11, synchronize, wait_for_arm9,
};

use crate::sim::{Action, EVENTS, HANDLES, PORTS, Sim};

/// The simulation as the sender and the receiver see it: the waits run the other threads.
struct Threads<'a> {
    sim: &'a Sim,
    shared: &'a Shared,
}

macro_rules! forward {
    ($this:expr; $($name:ident($($arg:ident: $type:ty),*) $(-> $result:ty)?;)*) => {
        $(fn $name(&self $(, $arg: $type)*) $(-> $result)? {
            $this(self).$name($($arg),*)
        })*
    };
}

impl Kernel for Threads<'_> {
    forward! {
        |s: &Self| -> &Sim { s.sim };
        wait_any(handles: &[u32], timeout: i64) -> (i32, u32);
        signal_event(event: u32);
        release_mutex(mutex: u32);
        release_semaphore(semaphore: u32);
        provide_buffers(pages: [Option<u8>; 4]);
        close_handle(handle: u32);
        accept_session(port: u32) -> Result<u32, u32>;
        receive_notification() -> Result<u32, u32>;
        publish_to_subscriber(notification: u32, flags: u32) -> u32;
    }

    fn wait(&self, handle: u32, timeout: i64) -> u32 {
        let result = self.sim.wait(handle, timeout);
        // The receiver waits for the thread of `pxi:srv11`.
        if handle == HANDLES.srv11_replied && self.shared.state(SRV11) == State::ReceivedFromArm9 {
            handle_srv11(self.shared, self, self.sim, &HANDLES);
        }
        result
    }

    fn reply_and_receive(
        &self,
        handles: &[u32],
        reply_target: u32,
        cmdbuf: &mut CommandBuffer,
    ) -> (i32, u32) {
        loop {
            let action = self
                .sim
                .world(|w| w.sender_wait(handles, reply_target, cmdbuf));
            match action {
                Action::Open { service, handle } => self.shared.set_session(service, handle),
                Action::Receive => receive(self.shared, self, self.sim, &HANDLES),
                Action::Return { index, result } => return (index, result),
            }
        }
    }
}

/// The thread of `pxi:srv11` up to its first wait, and after its last one.
struct Ended<'a>(&'a Sim);

impl Kernel for Ended<'_> {
    forward! {
        |s: &Self| -> &Sim { s.0 };
        wait(handle: u32, timeout: i64) -> u32;
        signal_event(event: u32);
        release_mutex(mutex: u32);
        release_semaphore(semaphore: u32);
        provide_buffers(pages: [Option<u8>; 4]);
        close_handle(handle: u32);
        accept_session(port: u32) -> Result<u32, u32>;
        receive_notification() -> Result<u32, u32>;
        publish_to_subscriber(notification: u32, flags: u32) -> u32;
        reply_and_receive(handles: &[u32], target: u32, cmdbuf: &mut CommandBuffer) -> (i32, u32);
    }

    fn wait_any(&self, _: &[u32], _: i64) -> (i32, u32) {
        (1, 0)
    }
}

/// Runs the module from its start to its end.
pub fn run(sim: &Sim) {
    let shared = Shared::new();
    wait_for_arm9(sim, sim, EVENTS);
    synchronize(sim);

    let threads = Threads {
        sim,
        shared: &shared,
    };
    run_srv11(&shared, &Ended(sim), sim, &HANDLES);
    let mut cmdbuf = [0; 64];
    Sender::new().run(&shared, &threads, sim, &HANDLES, &mut cmdbuf);
    run_receiver(&shared, &threads, sim, &HANDLES);

    for service in 0..9 {
        shared.set_session(service, 0);
    }
    run_main(&shared, sim, sim, &HANDLES, &PORTS);
}

/// A client that closes its session while another one waits for the service.
struct Reconnecting<'a> {
    sim: &'a Sim,
    shared: &'a Shared,
}

impl Kernel for Reconnecting<'_> {
    forward! {
        |s: &Self| -> &Sim { s.sim };
        wait(handle: u32, timeout: i64) -> u32;
        wait_any(handles: &[u32], timeout: i64) -> (i32, u32);
        signal_event(event: u32);
        release_mutex(mutex: u32);
        release_semaphore(semaphore: u32);
        provide_buffers(pages: [Option<u8>; 4]);
        accept_session(port: u32) -> Result<u32, u32>;
        receive_notification() -> Result<u32, u32>;
        publish_to_subscriber(notification: u32, flags: u32) -> u32;
    }

    fn reply_and_receive(&self, handles: &[u32], _: u32, _: &mut CommandBuffer) -> (i32, u32) {
        match handles {
            [.., FIRST_SESSION] => (handles.len() as i32 - 1, 0xc920_181a),
            _ => (0, 0),
        }
    }

    /// The main thread has the higher priority, so it accepts the next session before this ends.
    fn close_handle(&self, handle: u32) {
        if handle == FIRST_SESSION {
            assert_eq!(self.shared.session(0), 0);
            self.shared.set_session(0, SECOND_SESSION);
        }
    }
}

const FIRST_SESSION: u32 = 100;
const SECOND_SESSION: u32 = 101;

/// Returns whether the service belongs to the second client afterwards.
pub fn reconnect(sim: &Sim) -> bool {
    let shared = Shared::new();
    shared.set_session(0, FIRST_SESSION);
    let kernel = Reconnecting {
        sim,
        shared: &shared,
    };
    Sender::new().run(&shared, &kernel, sim, &HANDLES, &mut [0; 64]);
    shared.session(0) == SECOND_SESSION
}
