// SPDX-License-Identifier: MIT
//! The PXI registers and their interrupts.

use ctru_sys::RawHandle;
use ctru_sys::svc;
use luma_mmio::Reg;
use luma_module::require;
use luma_pxi_core::Fifo;

const BASE: usize = 0x1ec6_3000;

/// # Safety
///
/// `offset` and `T` must name a PXI register.
const unsafe fn register<T: luma_mmio::Width>(offset: usize) -> Reg<T> {
    // SAFETY: the RSF file maps the registers for this module. None of them reaches memory.
    unsafe { Reg::new(BASE + offset) }
}

// SAFETY: the offsets and widths are those of the PXI registers.
const SYNC: Reg<u32> = unsafe { register(0) };
// SAFETY: as above.
const BYTE_FROM_ARM9: Reg<u8> = unsafe { register(0) };
// SAFETY: as above.
const BYTE_TO_ARM9: Reg<u8> = unsafe { register(1) };
// SAFETY: as above.
const INTERRUPT: Reg<u8> = unsafe { register(3) };
// SAFETY: as above.
const CONTROL: Reg<u16> = unsafe { register(4) };
// SAFETY: as above.
const SEND: Reg<u32> = unsafe { register(8) };
// SAFETY: as above.
const RECEIVE: Reg<u32> = unsafe { register(12) };

const TRIGGER_ARM9: u8 = 1 << 6;
const ENABLE_ARM11_INTERRUPT: u8 = 1 << 7;

const SEND_FULL: u16 = 1 << 1;
const SEND_EMPTY_INTERRUPT: u16 = 1 << 2;
const CLEAR_SEND: u16 = 1 << 3;
const RECEIVE_EMPTY: u16 = 1 << 8;
const RECEIVE_INTERRUPT: u16 = 1 << 10;
const ACKNOWLEDGE_ERROR: u16 = 1 << 14;
const ENABLE: u16 = 1 << 15;
const KEPT: u16 = ENABLE | RECEIVE_INTERRUPT | SEND_EMPTY_INTERRUPT;

const SYNC_IRQ: u32 = 0x50;
const SEND_IRQ: u32 = 0x52;
const RECEIVE_IRQ: u32 = 0x53;

#[derive(Clone, Copy)]
pub struct Pxi;

impl Pxi {
    pub fn reset() {
        SYNC.write(0);
        CONTROL.write(CLEAR_SEND);
        for _ in 0..16 {
            RECEIVE.read();
        }
        CONTROL.write(0);
        CONTROL.write(ENABLE | ACKNOWLEDGE_ERROR | CLEAR_SEND);
    }

    /// Signals `events` when the receive FIFO is not empty and when the send FIFO is empty, and
    /// `sync` when Process9 asks for it.
    pub fn bind_interrupts(sync: u32, [receive, send]: [u32; 2]) {
        require(svc::bind_interrupt(
            RECEIVE_IRQ,
            RawHandle(receive),
            0,
            false,
        ));
        CONTROL.update(|control| control & KEPT | RECEIVE_INTERRUPT);
        require(svc::bind_interrupt(SEND_IRQ, RawHandle(send), 0, false));
        CONTROL.update(|control| control & KEPT | SEND_EMPTY_INTERRUPT);
        require(svc::bind_interrupt(SYNC_IRQ, RawHandle(sync), 0, false));
        INTERRUPT.update(|control| control | ENABLE_ARM11_INTERRUPT);
    }

    pub fn unbind_fifo_interrupts([receive, send]: [u32; 2]) {
        CONTROL.update(|control| control & (ENABLE | SEND_EMPTY_INTERRUPT));
        // The original ignores failures.
        let _ = svc::unbind_interrupt(RECEIVE_IRQ, RawHandle(receive));
        CONTROL.update(|control| control & (ENABLE | RECEIVE_INTERRUPT));
        let _ = svc::unbind_interrupt(SEND_IRQ, RawHandle(send));
    }

    pub fn unbind_sync_interrupt(sync: u32) {
        INTERRUPT.update(|control| control & !ENABLE_ARM11_INTERRUPT);
        let _ = svc::unbind_interrupt(SYNC_IRQ, RawHandle(sync));
    }
}

impl Fifo for Pxi {
    fn is_send_full(&self) -> bool {
        CONTROL.read() & SEND_FULL != 0
    }

    fn is_receive_empty(&self) -> bool {
        CONTROL.read() & RECEIVE_EMPTY != 0
    }

    fn push(&self, word: u32) {
        SEND.write(word);
    }

    fn pop(&self) -> u32 {
        RECEIVE.read()
    }

    fn send_byte(&self, byte: u8) {
        BYTE_TO_ARM9.write(byte);
    }

    fn received_byte(&self) -> u8 {
        BYTE_FROM_ARM9.read()
    }

    fn interrupt_arm9(&self) {
        INTERRUPT.update(|control| control | TRIGGER_ARM9);
    }
}
