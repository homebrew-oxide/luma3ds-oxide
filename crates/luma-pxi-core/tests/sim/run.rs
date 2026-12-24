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
