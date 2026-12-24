// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2022 Aurora Wright, TuxSH
//! Makes `hid` and `ir` call the hooks.

use ctru_sys::sync::Mutex;
use ctru_sys::{Result, ResultCode, os};
use luma_abi::svc::RosalinaState;

use super::hooks::Hooks;
use crate::memory::{ProcessMemory, open_process};
use crate::system;

/// Where the processes are changed right now.
struct Changes {
    hid: Option<HidPlaces>,
    ir: Option<IrPlaces>,
}

static CHANGES: Mutex<Changes> = Mutex::new(Changes {
    hid: None,
    ir: None,
});

/// Makes the processes call the hooks, or changes them back.
#[doc(alias = "InputRedirection_DoOrUndoPatches")]
pub(super) fn set_active(is_active: bool) -> Result {
    let mut changes = CHANGES.lock();
    system::toggle_state(RosalinaState::LOCK_INPUT);
    let result = if is_active {
        changes.make()
    } else {
        changes.undo()
    };
    system::toggle_state(RosalinaState::LOCK_INPUT);
    result
}

fn program(name: &[u8]) -> Result<ProcessMemory> {
    let process = open_process(name)?;
    ProcessMemory::map_program(process.raw()).map(|(memory, _)| memory)
}

impl Changes {
    fn make(&mut self) -> Result {
        let hooks = Hooks::get();
        if self.hid.is_none() {
            self.hid = Some(HidPlaces::hook(&program(b"hid")?, hooks)?);
        }
        // Older versions of `ir` know no additional controls.
        if self.ir.is_none() && os::kernel_version().minor() >= 44 {
            let places = program(b"ir").and_then(|code| IrPlaces::hook(&code, hooks));
            if let Err(code) = places {
                self.undo()?;
                return Err(code);
            }
            self.ir = places.ok();
        }
        Ok(())
    }

    fn undo(&mut self) -> Result {
        if let Some(places) = &self.hid {
            places.unhook(&program(b"hid")?);
            self.hid = None;
        }
        if let Some(places) = &self.ir {
            places.unhook(&program(b"ir")?);
            self.ir = None;
        }
        Ok(())
    }
}

/// The program of a process, as words.
trait Code {
    fn size(&self) -> u32;
    fn read(&self, offset: u32) -> u32;
    fn write(&self, offset: u32, value: u32);

    fn write_all(&self, offset: u32, values: &[u32]) {
        for (&value, offset) in values.iter().zip((offset..).step_by(4)) {
            self.write(offset, value);
        }
    }

    /// The first offset from `start` on with these words.
    fn find(&self, start: u32, words: &[u32]) -> Option<u32> {
        let last = self.size().checked_sub(size_of_val(words) as u32)?;
        (start..=last).step_by(4).find(|&start| {
            let mut offsets = (start..).step_by(4).zip(words);
            offsets.all(|(offset, &word)| self.read(offset) == word)
        })
    }
}

impl Code for ProcessMemory {
    fn size(&self) -> u32 {
        self.size()
    }

    fn read(&self, offset: u32) -> u32 {
        self.read_word(offset)
    }

    fn write(&self, offset: u32, value: u32) {
        self.write_word(offset, value);
    }
}

const fn missing(part: i32) -> ResultCode {
    ResultCode(-part)
}

/// `ldr pc, [pc, #-4]`. Jumps to the address in the next word.
const JUMP: u32 = 0xE51F_F004;

/// Address of the register with the buttons and a value for it.
const HID_REGISTER: [u32; 2] = [0x1EC4_6000, 0x4001];
/// Start of the function that asks `cdc:HID` for the state.
const HID_READ: [u32; 5] = [
    0xE92D_4070, // push {r4-r6, lr}
    0xE1A0_5001, // mov r5, r1
    0xEE1D_4F70, // mrc p15, 0, r4, c13, c0, 3
    0xE3A0_1801, // mov r1, #0x10000
    0xE5A4_1080, // str r1, [r4, #0x80]!
];

/// Where `hid` gets changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct HidPlaces {
    registers: [u32; 2],
    read: u32,
}

impl HidPlaces {
    /// Lets the hook read touch screen and circle pad, and `hid` take the buttons from the input
    /// of the hook.
    #[doc(alias = "InputRedirection_DoUndoHidPatches")]
    fn hook(code: &impl Code, hooks: &Hooks) -> Result<Self> {
        let first = code.find(0, &HID_REGISTER).ok_or(missing(1))?;
        let second = code.find(first + 8, &HID_REGISTER).ok_or(missing(2))?;
        let read = code.find(0, &HID_READ).ok_or(missing(3))?;

        code.write(first, hooks.input);
        code.write(second, hooks.input);
        let jump = [
            0xE59F_3004, // ldr r3, [pc, #4]
            0xE59F_C004, // ldr r12, [pc, #4]
            0xE12F_FF1C, // bx r12
            hooks.input,
            hooks.read_input,
        ];
        code.write_all(read, &jump);
        Ok(Self {
            registers: [first, second],
            read,
        })
    }

    fn unhook(&self, code: &impl Code) {
        for register in self.registers {
            code.write_all(register, &HID_REGISTER);
        }
        code.write_all(self.read, &HID_READ);
    }
}

/// Where `ir` gets changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct IrPlaces {
    read: u32,
    /// The call at the end of [`IR_READ`].
    call: u32,
    wait: u32,
    has_old_wait: bool,
    flag: u32,
}

/// Asks the chip with the additional controls. The call of the function for that follows.
const IR_READ: [u32; 4] = [
    0xE594_0000, // ldr r0, [r4]
    0xE1A0_1005, // mov r1, r5
    0xE3A0_3005, // mov r3, #5
    0xE3A0_2011, // mov r2, #17
];

impl IrPlaces {
    fn find(code: &impl Code) -> Result<Self> {
        /// Waits for the interrupt of the infrared chip.
        const WAIT: [u32; 3] = [
            SVC_WAIT,    // svc 0x24
            0xE1B0_1FA0, // movs r1, r0, lsr #31
            0xE1A0_A000, // mov r10, r0
        ];
        /// The same place in system version 8.1.
        const OLD_WAIT: [u32; 2] = [
            OLD_WAIT_END,
            0xE5D7_0000, // ldrb r0, [r7]
        ];
        const FLAG: [u32; 2] = [
            FLAG_CHECK,
            0xE3A0_B080, // mov r11, #0x80
        ];

        let read = code.find(0, &IR_READ).ok_or(missing(1))?;
        let wait = code.find(0, &WAIT);
        let old_wait = || code.find(0, &OLD_WAIT).ok_or(missing(2));
        Ok(Self {
            read,
            call: code.read(read + 16),
            wait: wait.map_or_else(old_wait, Ok)?,
            has_old_wait: wait.is_none(),
            flag: code.find(0, &FLAG).ok_or(missing(3))?,
        })
    }

    /// Lets the hook read the additional controls.
    #[doc(alias = "InputRedirection_DoUndoIrPatches")]
    fn hook(code: &impl Code, hooks: &Hooks) -> Result<Self> {
        let places = Self::find(code)?;
        let address = |offset| ProcessMemory::PROGRAM_ADDRESS + offset;
        hooks.set_ir_addresses(
            branch_target(address(places.read) + 16, places.call),
            address(places.wait) + 4,
        );
        let call = [
            0xE594_0000, // ldr r0, [r4]
            0xE1A0_1005, // mov r1, r5
            0xE59F_C000, // ldr r12, [pc]
            0xE12F_FF3C, // blx r12
            hooks.read_ir_input,
        ];
        code.write_all(places.read, &call);
        if places.has_old_wait {
            code.write(places.wait, 0xE3A0_0000); // mov r0, #0
        } else {
            // The hook still waits, but goes on without the interrupt. Not waiting at all would
            // slow the console down.
            code.write_all(places.wait - 4, &[JUMP, hooks.wait]);
        }
        code.write(places.flag, 0xE315_0000); // tst r5, #0
        Ok(places)
    }

    fn unhook(&self, code: &impl Code) {
        code.write_all(self.read, &IR_READ);
        code.write(self.read + 16, self.call);
        if self.has_old_wait {
            code.write(self.wait, OLD_WAIT_END);
        } else {
            let wait = [0xE590_0000, SVC_WAIT]; // ldr r0, [r0]
            code.write_all(self.wait - 4, &wait);
        }
        code.write(self.flag, FLAG_CHECK);
    }
}

/// `svc 0x24`, which waits for one object.
const SVC_WAIT: u32 = 0xEF00_0024;
/// `adc r6, r12, r0`
const OLD_WAIT_END: u32 = 0xE0AC_6000;
/// `cmp r5, #0`
const FLAG_CHECK: u32 = 0xE355_0000;

/// Where a branch at `address` goes to.
#[doc(alias = "decodeArmBranch")]
const fn branch_target(address: u32, instruction: u32) -> u32 {
    let offset = ((instruction << 8) as i32 >> 6) as u32;
    address.wrapping_add(8).wrapping_add(offset)
}

#[cfg(test)]
mod tests {
    use core::cell::Cell;

    use luma_mmio::Regs;

    use super::*;
    use crate::testing::Hash;

    const SIZE: usize = 0x400;

    /// Words of a program.
    struct TestCode([Cell<u32>; SIZE]);

    impl Code for TestCode {
        fn size(&self) -> u32 {
            4 * SIZE as u32
        }

        fn read(&self, offset: u32) -> u32 {
            self.0[offset as usize / 4].get()
        }

        fn write(&self, offset: u32, value: u32) {
            self.0[offset as usize / 4].set(value);
        }
    }

    impl TestCode {
        fn new(seed: &mut u32, parts: &[(u32, &[u32])]) -> Self {
            let this = Self([const { Cell::new(0) }; SIZE]);
            for word in &this.0 {
                *seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
                word.set(*seed);
            }
            for &(index, words) in parts {
                this.write_all(4 * index, words);
            }
            this
        }

        fn hash(&self) -> u32 {
            let mut hash = Hash::default();
            self.0.iter().for_each(|word| hash.add(word.get()));
            hash.0
        }
    }

    /// Addresses that the hashes of the original were made with. `words` gets the variables.
    #[allow(unsafe_code)]
    fn hooks(words: &mut [u32; 6]) -> Hooks {
        let address = words.as_mut_ptr().expose_provenance();
        // SAFETY: the registers only live as long as the words.
        unsafe {
            Hooks {
                input: 0x9000_0000,
                read_input: 0x9000_0100,
                read_ir_input: 0x9000_0200,
                wait: 0x9000_0300,
                network_input: Regs::new(address),
                network_ir_input: Regs::new(address + 12),
                ir_addresses: [Regs::new(address + 16), Regs::new(address + 20)],
            }
        }
    }

    #[test]
    fn changes_the_code_like_the_original() {
        let new_wait: (u32, &[u32]) = (0x2FF, &[0xE590_0000, SVC_WAIT, 0xE1B0_1FA0, 0xE1A0_A000]);
        let old_wait: (u32, &[u32]) = (0x300, &[OLD_WAIT_END, 0xE5D7_0000]);
        // The original finds and changes these programs.
        let expected = [
            (new_wait, [0x518C_4B43, 0xC692_515D]),
            (old_wait, [0x28DD_1154, 0xA4EC_FA3E]),
        ];
        for (wait, [clean, hooked]) in expected {
            let mut words = [0; 6];
            let hooks = hooks(&mut words);
            let mut seed = 1;
            let register = &HID_REGISTER;
            let hid = [(0x20, &HID_READ[..]), (0x51, register), (0x155, register)];
            let hid = TestCode::new(&mut seed, &hid);
            let read = [IR_READ[0], IR_READ[1], IR_READ[2], IR_READ[3], 0xEBFF_FFD0];
            let flag = [FLAG_CHECK, 0xE3A0_B080];
            let ir = TestCode::new(&mut seed, &[(0x100, &read), (0x203, &flag), wait]);

            assert_eq!((hid.hash(), ir.hash()), (0x07D3_4F3F, clean));
            let hid_places = HidPlaces::hook(&hid, &hooks).unwrap();
            let ir_places = IrPlaces::hook(&ir, &hooks).unwrap();
            assert_eq!((hid.hash(), ir.hash()), (0x43CE_1FC3, hooked));
            let start = ProcessMemory::PROGRAM_ADDRESS;
            assert_eq!(words[4..], [start + 0x358, start + 0xC04]);

            hid_places.unhook(&hid);
            ir_places.unhook(&ir);
            assert_eq!((hid.hash(), ir.hash()), (0x07D3_4F3F, clean));
        }
    }

    #[test]
    fn tells_what_is_missing() {
        let mut words = [0; 6];
        let hooks = hooks(&mut words);
        let check = |parts: &[(u32, &[u32])], hid, ir| {
            let code = TestCode::new(&mut 1, parts);
            let before = code.hash();
            assert_eq!(HidPlaces::hook(&code, &hooks), Err(ResultCode(hid)));
            assert_eq!(IrPlaces::hook(&code, &hooks), Err(ResultCode(ir)));
            assert_eq!(code.hash(), before);
        };
        check(&[], -1, -1);
        let register = (0x10, &HID_REGISTER[..]);
        let read = (0x40, &IR_READ[..]);
        check(&[register, read], -2, -2);
        let old_wait = (0x50, &[OLD_WAIT_END, 0xE5D7_0000][..]);
        check(&[register, (0x12, &HID_REGISTER), read, old_wait], -3, -3);
    }
}
