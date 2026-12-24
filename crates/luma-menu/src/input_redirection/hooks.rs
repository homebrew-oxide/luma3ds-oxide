// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2022 Aurora Wright, TuxSH
//! Code that runs in `hid` and `ir`, and what it shares with Rosalina.
//!
//! All processes see the physical memory at the same address and without a cache. The code only
//! uses addresses there, so it needs no memory of the other processes.

use luma_mmio::Regs;
#[cfg(target_os = "horizon")]
use {crate::display::PHYSICAL, ctru_sys::sync::OnceLock};

/// Addresses of the parts, as all processes see them.
pub(super) struct Hooks {
    /// What `hid` takes for registers: the state that it uses, that of the console, and that from
    /// the network.
    #[doc(alias = "hidData")]
    pub input: u32,
    #[doc(alias = "hidCodePatchFunc")]
    pub read_input: u32,
    #[doc(alias = "irCodePatchFunc")]
    pub read_ir_input: u32,
    #[doc(alias = "syncHookCode")]
    pub wait: u32,
    /// Buttons, touch and circle pad from the network.
    pub network_input: Regs<u32, 3, 4>,
    #[doc(alias = "irData")]
    pub network_ir_input: Regs<u32, 1, 4>,
    /// Address of the function that `read_ir_input` calls first, and the one that `wait` goes on
    /// at.
    pub ir_addresses: [Regs<u32, 1, 4>; 2],
}

impl Hooks {
    pub fn set_input(&self, input: [u32; 3]) {
        for (index, value) in input.into_iter().enumerate() {
            self.network_input.at(index).write(value);
        }
    }

    pub fn set_ir_input(&self, input: u32) {
        self.network_ir_input.at(0).write(input);
    }

    pub fn set_ir_addresses(&self, read: u32, after_wait: u32) {
        self.ir_addresses[0].at(0).write(read);
        self.ir_addresses[1].at(0).write(after_wait);
    }
}

#[cfg(target_os = "horizon")]
#[allow(unsafe_code)]
mod linked {
    use super::{Hooks, OnceLock, PHYSICAL, Regs};

    core::arch::global_asm!(include_str!("hooks.s"), options(raw));

    unsafe extern "C" {
        static luma_redirection_read_input: u8;
        static luma_redirection_read_ir_input: u8;
        static luma_redirection_i2c_read: u8;
        static luma_redirection_wait: u8;
        static luma_redirection_after_wait: u8;
        static luma_redirection_input: u8;
        static luma_redirection_network_input: u8;
        static luma_redirection_network_ir_input: u8;
    }

    static HOOKS: OnceLock<Hooks> = OnceLock::new();

    impl Hooks {
        pub fn get() -> &'static Self {
            if let Some(hooks) = HOOKS.get() {
                return hooks;
            }
            // Another thread may do the same at the same time, with the same values.
            let _ = HOOKS.set(Self::linked());
            luma_module::require(HOOKS.get().ok_or(()))
        }

        fn linked() -> Self {
            // The section does not cross the border of a page.
            let shared = |part: *const u8| {
                let address = luma_svc::physical_address(part.addr() as u32, false);
                luma_module::require(address.ok_or(())) | PHYSICAL as u32
            };
            // SAFETY: the words belong to the section of the hooks, which stays mapped. Only the
            // hooks use them, and they allow any value. Values for addresses come from the code of
            // the process that they are for.
            unsafe {
                Self {
                    input: shared(&raw const luma_redirection_input),
                    read_input: shared(&raw const luma_redirection_read_input),
                    read_ir_input: shared(&raw const luma_redirection_read_ir_input),
                    wait: shared(&raw const luma_redirection_wait),
                    network_input: Regs::new(
                        shared(&raw const luma_redirection_network_input) as usize
                    ),
                    network_ir_input: Regs::new(
                        shared(&raw const luma_redirection_network_ir_input) as usize,
                    ),
                    ir_addresses: [
                        Regs::new(shared(&raw const luma_redirection_i2c_read) as usize),
                        Regs::new(shared(&raw const luma_redirection_after_wait) as usize),
                    ],
                }
            }
        }
    }
}

#[cfg(not(target_os = "horizon"))]
impl Hooks {
    pub fn get() -> &'static Self {
        panic!("only the console runs other processes");
    }
}
