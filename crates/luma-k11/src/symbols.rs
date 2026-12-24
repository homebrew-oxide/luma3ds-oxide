// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! Search for functions and data of the official kernel.
//!
//! The patterns fit all kernels that Luma3DS supports. A kernel without one of them makes the search
//! run until it leaves the memory.

use crate::arm::{branch, branch_target};
use crate::objects::InterruptData;

/// Memory of the kernel.
pub trait KernelMemory {
    fn word(&self, address: u32) -> u32;
}

/// Virtual address of the exception vectors and the code behind them.
const VECTORS: u32 = 0xFFFF_0000;

const PUSH: u32 = 0xE92D;
const LOAD_LITERAL: u32 = 0xE59F;
const CALL: u32 = 0xEB00;
const NOP: u32 = 0xE320_F000;

/// A place in the code of the kernel.
struct Cursor<'a, M> {
    memory: &'a M,
    address: u32,
}

impl<M> Clone for Cursor<'_, M> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<M> Copy for Cursor<'_, M> {}

impl<M: KernelMemory> Cursor<'_, M> {
    fn at(self, address: u32) -> Self {
        Self { address, ..self }
    }

    fn skip(self, instructions: i32) -> Self {
        self.at(self.address.wrapping_add_signed(4 * instructions))
    }

    fn word(self) -> u32 {
        self.memory.word(self.address)
    }

    fn word_at(self, instructions: i32) -> u32 {
        self.skip(instructions).word()
    }

    /// Where the branch at this place goes.
    fn target(self) -> Self {
        self.at(branch_target(self.address, self.word()))
    }

    /// Word that the instruction at this place loads relative to the program counter.
    fn literal(self, offset_mask: u32) -> u32 {
        self.word_at(2 + (self.word() & offset_mask) as i32 / 4)
    }

    /// First place from here on that starts with `pattern`.
    #[inline(never)]
    fn find(mut self, pattern: &[u32]) -> Self {
        while !(0..)
            .zip(pattern)
            .all(|(index, word)| self.word_at(index) == *word)
        {
            self = self.skip(1);
        }
        self
    }

    /// First place from here on where the high halves of the instructions are `pattern`.
    #[inline(never)]
    fn find_high(mut self, pattern: &[u32]) -> Self {
        while !(0..)
            .zip(pattern)
            .all(|(index, high)| self.word_at(index) >> 16 == *high)
        {
            self = self.skip(1);
        }
        self
    }

    /// Last place up to here where `test` is true for the instruction.
    fn find_back(mut self, test: impl Fn(u32) -> bool) -> Self {
        while !test(self.word()) {
            self = self.skip(-1);
        }
        self
    }
}

/// A word to write into the code of the kernel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Patch {
    pub address: u32,
    pub instruction: u32,
}

/// Addresses of what the extension uses of the official kernel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct Symbols {
    #[doc(alias = "criticalSectionLock")]
    pub critical_section: u32,
    #[doc(alias = "threadList")]
    pub threads: u32,
    #[doc(alias = "synchronizationMutex")]
    pub synchronization_mutex: u32,
    #[doc(alias = "fcramDescriptor")]
    pub fcram: u32,
    #[doc(alias = "interruptManager")]
    pub interrupt_manager: u32,
    /// Byte that says that the kernel runs on a development unit.
    #[doc(alias = "isDevUnit")]
    pub is_development_unit: u32,

    #[doc(alias = "KRecursiveLock__Lock")]
    pub lock: u32,
    #[doc(alias = "KRecursiveLock__Unlock")]
    pub unlock: u32,
    #[doc(alias = "KObjectMutex__WaitAndAcquire")]
    pub wait_for_mutex: u32,
    #[doc(alias = "KObjectMutex__ErrorOccured")]
    pub wake_mutex_waiters: u32,
    #[doc(alias = "KAutoObject__AddReference")]
    pub add_reference: u32,
    #[doc(alias = "KProcessHandleTable__ToKProcess")]
    pub process_by_handle: u32,
    #[doc(alias = "KProcessHandleTable__ToKThread")]
    pub thread_by_handle: u32,
    #[doc(alias = "KProcessHandleTable__ToKAutoObject")]
    pub object_by_handle: u32,
    #[doc(alias = "KProcessHandleTable__CreateHandle")]
    pub create_handle: u32,
    #[doc(alias = "KEvent__Signal")]
    pub signal_event_object: u32,
    #[doc(alias = "WaitSynchronization1")]
    pub wait_synchronization: u32,
    #[doc(alias = "KScheduler__AdjustThread")]
    pub adjust_thread: u32,
    #[doc(alias = "InterruptManager__MapInterrupt")]
    pub map_interrupt: u32,
    #[doc(alias = "SignalDebugEvent")]
    pub signal_debug_event: u32,

    #[doc(alias = "KProcessHwInfo__QueryMemory")]
    pub query_memory: u32,
    /// Finds the wrong function in system versions 4 to 6.
    #[doc(alias = "KProcessHwInfo__UnmapProcessMemory")]
    pub unmap_process_memory: u32,
    #[doc(alias = "KProcessHwInfo__CheckVaState")]
    pub check_state: u32,
    #[doc(alias = "KProcessHwInfo__GetListOfKBlockInfoForVA")]
    pub list_blocks: u32,
    #[doc(alias = "KProcessHwInfo__MapListOfKBlockInfo")]
    pub map_blocks: u32,
    #[doc(alias = "KLinkedList_KBlockInfo__Clear")]
    pub clear_blocks: u32,
    #[doc(alias = "doControlMemory")]
    pub change_memory: u32,
    #[doc(alias = "kAlloc")]
    pub allocate_pages: u32,
    #[doc(alias = "flushDataCacheRange")]
    pub flush_data_cache: u32,
    #[doc(alias = "invalidateInstructionCacheRange")]
    pub invalidate_instruction_cache: u32,

    #[doc(alias = "kernelUsrCopyFuncsStart")]
    pub user_copy_start: u32,
    #[doc(alias = "kernelUsrCopyFuncsEnd")]
    pub user_copy_end: u32,
    #[doc(alias = "usrToKernelMemcpy8")]
    pub copy_from_user: u32,
    #[doc(alias = "usrToKernelStrncpy")]
    pub copy_string_from_user: u32,
    #[doc(alias = "kernelToUsrMemcpy8")]
    pub copy_to_user: u32,
    #[doc(alias = "kernelToUsrMemcpy32")]
    pub copy_words_to_user: u32,

    #[doc(alias = "initFPU")]
    pub start_fpu: u32,
    #[doc(alias = "mcuReboot")]
    pub reboot: u32,
    #[doc(alias = "coreBarrier")]
    pub core_barrier: u32,
    #[doc(alias = "svcFallbackHandler")]
    pub unknown_syscall: u32,
    #[doc(alias = "officialPostProcessSvc")]
    pub postprocess_syscall: u32,

    /// First entry of the table of the supervisor calls.
    #[doc(alias = "officialSVCs")]
    pub syscall_table: u32,
    /// Supervisor calls behind their code for the registers.
    #[doc(alias = "ControlMemory")]
    pub control_memory: u32,
    #[doc(alias = "CreateThread")]
    pub create_thread: u32,
    #[doc(alias = "CreateEvent")]
    pub create_event: u32,
    #[doc(alias = "GetHandleInfo")]
    pub handle_info: u32,
    #[doc(alias = "GetSystemInfo")]
    pub system_info: u32,
    #[doc(alias = "GetProcessInfo")]
    pub process_info: u32,
    #[doc(alias = "GetThreadInfo")]
    pub thread_info: u32,
    #[doc(alias = "ConnectToPort")]
    pub connect_to_port: u32,
    #[doc(alias = "KernelSetState")]
    pub kernel_set_state: u32,
    /// Supervisor calls whose arguments are in the first four registers anyway.
    pub exit_process: u32,
    #[doc(alias = "SignalEvent")]
    pub signal_event: u32,
    #[doc(alias = "CloseHandle")]
    pub close_handle: u32,
    #[doc(alias = "SendSyncRequest")]
    pub send_sync_request: u32,
    pub break_process: u32,
    #[doc(alias = "UnmapProcessMemory")]
    pub unmap_process_memory_call: u32,
    pub terminate_process: u32,

    /// Makes `ERRF:Throw` in the kernel skip its own crash screen.
    pub fatal_error_patch: Patch,
    #[doc(alias = "KProcessHwInfo__MapL1Section_Hook")]
    pub map_sections: u32,
    #[doc(alias = "KProcessHwInfo__MapL2Section_Hook")]
    pub map_pages: u32,
}

impl Symbols {
    /// Entries of the table of the supervisor calls.
    pub const SYSCALL_COUNT: u32 = 0x7E;

    /// Looks for everything, and fills in all fields at their place, because the kernel has little
    /// stack when it starts. `handlers` are the addresses that the vectors for undefined
    /// instructions, supervisor calls, prefetch aborts and data aborts had, and
    /// `exception_stack_top` is the end of the stack that they use.
    #[doc(alias("findUsefulSymbols", "installMmuHooks"))]
    #[inline(never)]
    pub fn find(
        &mut self,
        memory: &impl KernelMemory,
        handlers: &[u32; 4],
        exception_stack_top: u32,
    ) {
        let [_, syscall_handler, _, data_abort_handler] = *handlers;
        let code = Cursor { memory, address: 0 };
        // The address of the kernel depends on its version.
        let text = code.at(syscall_handler & !0xFFFF);
        let vectors = code.at(VECTORS);
        // The entry for call 0 is null.
        let table = code.at(syscall_handler).find(&[0]).address;
        self.syscall_table = table;
        let syscall = |number: u32| code.at(memory.word(table + 4 * number));

        let place = text.find_high(&[LOAD_LITERAL, 0xE3A0, 0xE3A0, 0xE1A0, CALL]);
        self.fcram = place.literal(0xFFFF);
        let allocate = place.find(&[0xE1A0_0005, NOP]).skip(2).target();
        self.allocate_pages = allocate.find_high(&[CALL]).target().address;

        let patch = vectors.find(&[0xE1A0_4005]).skip(1);
        self.fatal_error_patch = Patch {
            address: patch.address,
            instruction: branch(patch.address, patch.skip(51).address),
        };
        let place = patch.skip(1).find(&[0xE210_0102]);
        self.query_memory = place.skip(-1).target().address;
        let place = place.find(&[0xE1A0_D002]).skip(3);
        self.start_fpu = place.address;
        let place = place.find(&[0xE3A0_A0C2]).skip(-1);
        self.reboot = place.address;
        self.core_barrier = place.skip(-4).target().address;

        let place = code.at(syscall_handler).find(&[0xE1A0_0009]);
        self.unknown_syscall = place.skip(1).target().address;
        let place = place.find(&[0xE92D_000F]);
        self.postprocess_syscall = place.skip(1).target().address;

        let place = syscall(0x76).skip(5).target();
        self.process_by_handle = place.address;
        let place = place.find(&[0xE1A0_0004]);
        self.add_reference = place.skip(1).target().address;
        self.object_by_handle = place.find(&[NOP]).skip(1).target().address;

        // KThread::Terminate
        let place = syscall(0x09).skip(3).target().find(&[0xE5D4_2034]).skip(-2);
        self.critical_section = place.literal(0xFF);
        self.lock = place.skip(1).target().address;
        let place = place.skip(4).find_high(&[LOAD_LITERAL]);
        self.unlock = place.skip(1).target().address;

        // KEvent::Clear
        let place = syscall(0x19).find(&[0xE1A0_4005]).skip(1).target();
        self.synchronization_mutex = place.find(&[0xE8BD_8070]).word_at(1);
        let place = syscall(0x18).find(&[0xE1A0_4005]);
        self.signal_event_object = place.skip(1).target().address;
        let place = syscall(0x24).find(&[0xE59F_004C]);
        self.wait_synchronization = place.skip(6).target().address;

        let place = syscall(0x33).skip(3).target().find(&[0xE1A0_5000]);
        self.create_handle = place.skip(-1).target().address;
        let place = syscall(0x34).skip(3).target().find(&[0xD900_1BF7]);
        self.threads = place.word_at(1);
        let mut place = syscall(0x37).skip(3).target().skip(5);
        if place.word() >> 16 != CALL {
            place = place.skip(2);
        }
        self.thread_by_handle = place.target().address;

        let place = syscall(0x50)
            .find(&[0xE1A0_5000, 0xE210_0102, 0x5A00_000B])
            .skip(-1);
        self.map_interrupt = place.target().address;
        self.interrupt_manager = place.skip(-6).literal(0xFFF);
        let place = syscall(0x54).find(&[0xE8BD_8008]);
        self.flush_data_cache = memory.word(place.word_at(1)).wrapping_add(12);

        let place = syscall(0x72).find(&[0xE204_1102]);
        self.unmap_process_memory = place.skip(-1).target().address;

        // Either of two register lists, depending on the version.
        let mut place = syscall(0x70);
        while !matches!(place.word(), 0xE888_1200 | 0xE889_1900) {
            place = place.skip(1);
        }
        let place = place.skip(1).target().find(&[0xE210_1102]);
        self.check_state = place.skip(-1).target().address;
        let place = place.find(&[0xE28D_1008]);
        self.list_blocks = place.skip(1).target().address;
        let place = place.find(&[0xE200_0102]);
        self.map_blocks = place.skip(-1).target().address;
        let place = place.find(&[0xE8BD_8FF0]);
        self.clear_blocks = place.skip(-6).target().address;
        let place = code.at(self.map_blocks).find(&[0xE1A0_000B]);
        self.change_memory = place.skip(1).target().address;

        let place = syscall(0x7C).find(&[0x0353_0000]).skip(1);
        self.wait_for_mutex = place.target().address;
        self.wake_mutex_waiters = place.find(&[NOP]).skip(1).target().address;

        let place = code.at(data_abort_handler).find(&[exception_stack_top]);
        self.user_copy_start = place.word_at(1);
        self.user_copy_end = place.word_at(2);
        // Each of the functions starts with `cmp r2, #0`.
        let mut place = code.at(self.user_copy_start);
        let mut copy_functions = [0; 6];
        for function in &mut copy_functions {
            place = place.find(&[0xE352_0000]);
            *function = place.address;
            place = place.skip(1);
        }
        [
            self.copy_from_user,
            _,
            self.copy_string_from_user,
            self.copy_to_user,
            self.copy_words_to_user,
            _,
        ] = copy_functions;

        let behind_registers =
            |number, instructions| syscall(number).skip(instructions).target().address;
        self.control_memory = behind_registers(0x01, 5);
        self.create_thread = behind_registers(0x08, 5);
        self.create_event = behind_registers(0x17, 3);
        self.handle_info = behind_registers(0x29, 3);
        self.system_info = behind_registers(0x2A, 3);
        self.process_info = behind_registers(0x2B, 3);
        self.thread_info = behind_registers(0x2C, 3);
        self.connect_to_port = behind_registers(0x2D, 3);
        self.kernel_set_state = syscall(0x7C).skip(1).address;
        self.exit_process = syscall(0x03).address;
        self.signal_event = syscall(0x18).address;
        self.close_handle = syscall(0x23).address;
        self.send_sync_request = syscall(0x32).address;
        self.break_process = syscall(0x3C).address;
        self.unmap_process_memory_call = syscall(0x72).address;
        self.terminate_process = syscall(0x76).address;

        let place = vectors.find(&[0xE3A0_1002, 0xE3A0_0004]);
        self.signal_debug_event = place.skip(2).target().address;
        self.is_development_unit = place.find(&[0x0960_07F9]).word_at(-1);

        // The vtable of an interrupt event of core 1 lies at the start of the constants.
        let event =
            memory.word(self.interrupt_manager + (32 + 0x1D) * size_of::<InterruptData>() as u32);
        let text_end = (memory.word(event) & !0xFFF).wrapping_sub(12);
        let mut place = text;
        while place.address < text_end {
            match (place.word(), place.word_at(1)) {
                (0xE5D1_3034, 0xE153_0002) => self.adjust_thread = place.address,
                (0xE351_0B1A, 0xE3A0_6000) => {
                    let start = place.find_back(|word| word == 0xE92D_40F8);
                    self.invalidate_instruction_cache = start.address;
                }
                _ => {}
            }
            place = place.skip(1);
        }

        let function_start =
            |place: Cursor<'_, _>| place.find_back(|word| word >> 16 == PUSH).address;
        self.map_pages = function_start(text.find(&[0xE3A0_5801, 0xE201_0EE3]));
        self.map_sections = function_start(text.find(&[0x13A0_A401, 0x03A0_A601]));
    }

    /// Replaces the three instructions behind the start of [`Self::map_sections`] or
    /// [`Self::map_pages`] by a call of `hook`, which has to do what they did.
    pub const fn mmu_hook(function: u32, hook: u32) -> [Patch; 3] {
        const ADD_LR_PC_4: u32 = 0xE28F_E004;
        const LOAD_PC: u32 = 0xE51F_F004;
        [
            Patch {
                address: function + 4,
                instruction: ADD_LR_PC_4,
            },
            Patch {
                address: function + 8,
                instruction: LOAD_PC,
            },
            Patch {
                address: function + 12,
                instruction: hook,
            },
        ]
    }
}

#[cfg(test)]
mod tests {
    extern crate std;

    use std::collections::BTreeMap;

    use super::*;

    const TEXT: u32 = 0xFFF0_0000;
    const HANDLER: u32 = TEXT + 0x8000;
    const TABLE: u32 = HANDLER + 0x40;
    const DATA_ABORT: u32 = TEXT + 0x9000;
    const RODATA: u32 = TEXT + 0xA000;
    const STACK_TOP: u32 = 0xFFFF_3000;
    const MANAGER: u32 = 0xFFF9_0000;

    /// Code with only the instructions that the search looks at.
    #[derive(Default)]
    struct Image(BTreeMap<u32, u32>);

    impl KernelMemory for Image {
        fn word(&self, address: u32) -> u32 {
            self.0.get(&address).copied().unwrap_or(0xE1A0_0000)
        }
    }

    impl Image {
        fn put(&mut self, address: u32, words: &[u32]) {
            for (index, word) in (0..).zip(words) {
                self.0.insert(address + 4 * index, *word);
            }
        }

        fn call(&mut self, address: u32, target: u32) {
            self.put(address, &[branch(address, target) | 1 << 24]);
        }

        /// Address of supervisor call `number`.
        fn syscall(&self, number: u32) -> u32 {
            self.word(TABLE + 4 * number)
        }
    }

    /// Function number `index` that code of the kernel calls.
    const fn function(index: u32) -> u32 {
        TEXT + 0x6000 + 0x20 * index
    }

    fn image() -> Image {
        let mut image = Image::default();
        for number in 0..Symbols::SYSCALL_COUNT {
            image.put(TABLE + 4 * number, &[TEXT + 0x1000 + 0x80 * number]);
        }
        image.put(TABLE, &[0]);

        // Allocator
        image.put(
            TEXT + 0x100,
            &[0xE59F_0010, 0xE3A0_1000, 0xE3A0_2000, 0xE1A0_4000],
        );
        image.call(TEXT + 0x110, function(0));
        image.put(TEXT + 0x118, &[0x1234_0000, 0xE1A0_0005, NOP]);
        image.call(TEXT + 0x124, TEXT + 0x140);
        image.call(TEXT + 0x144, function(1));

        // Code behind the vectors
        let vectors = VECTORS + 0x100;
        image.put(vectors, &[0xE1A0_4005]);
        image.call(vectors + 0x10, function(2));
        image.put(vectors + 0x14, &[0xE210_0102, 0xE1A0_D002]);
        image.call(vectors + 0x2C, function(3));
        image.put(vectors + 0x40, &[0xE3A0_A0C2, 0xE3A0_1002, 0xE3A0_0004]);
        image.call(vectors + 0x4C, function(4));
        image.put(vectors + 0x50, &[0xFFF9_8000, 0x0960_07F9]);

        // Supervisor call handler
        image.put(HANDLER + 8, &[0xE1A0_0009]);
        image.call(HANDLER + 0xC, function(5));
        image.put(HANDLER + 0x10, &[0xE92D_000F]);
        image.call(HANDLER + 0x14, function(6));

        let handles = function(7);
        image.call(image.syscall(0x76) + 20, handles);
        image.put(handles + 4, &[0xE1A0_0004]);
        image.call(handles + 8, function(8));
        image.put(handles + 12, &[NOP]);
        image.call(handles + 16, function(9));

        let terminate = TEXT + 0x200;
        image.call(image.syscall(0x09) + 12, terminate);
        image.put(terminate, &[0xE59F_0010]);
        image.call(terminate + 4, function(10));
        image.put(terminate + 8, &[0xE5D4_2034]);
        image.put(terminate + 24, &[0xFFF9_9000, 0xE59F_0000]);
        image.call(terminate + 32, function(11));

        for (number, target) in [(0x18, function(12)), (0x19, TEXT + 0x240)] {
            let start = image.syscall(number);
            image.put(start, &[0xE1A0_4005]);
            image.call(start + 4, target);
        }
        image.put(TEXT + 0x244, &[0xE8BD_8070, 0xFFF9_A000]);
        let wait = image.syscall(0x24);
        image.put(wait, &[0xE59F_004C]);
        image.call(wait + 24, function(13));

        image.call(image.syscall(0x33) + 12, TEXT + 0x260);
        image.call(TEXT + 0x260, function(14));
        image.put(TEXT + 0x264, &[0xE1A0_5000]);
        image.call(image.syscall(0x34) + 12, TEXT + 0x280);
        image.put(TEXT + 0x284, &[0xD900_1BF7, 0xFFF9_B000]);
        image.call(image.syscall(0x37) + 12, TEXT + 0x2A0);
        image.call(TEXT + 0x2A0 + 28, function(15));

        let bind = image.syscall(0x50);
        image.put(bind, &[0xE59F_0020]);
        image.call(bind + 24, function(16));
        image.put(bind + 28, &[0xE1A0_5000, 0xE210_0102, 0x5A00_000B, MANAGER]);
        image.put(image.syscall(0x54), &[0xE8BD_8008, TEXT + 0x2E0]);
        image.put(TEXT + 0x2E0, &[function(17)]);
        let unmap = image.syscall(0x72);
        image.call(unmap + 4, function(18));
        image.put(unmap + 8, &[0xE204_1102]);

        let map = TEXT + 0x300;
        image.put(image.syscall(0x70), &[0xE888_1200]);
        image.call(image.syscall(0x70) + 4, map);
        image.call(map, function(19));
        image.put(map + 4, &[0xE210_1102, 0xE28D_1008]);
        image.call(map + 12, function(20));
        image.call(map + 16, function(21));
        image.put(map + 20, &[0xE200_0102]);
        image.call(map + 24, function(22));
        image.put(map + 48, &[0xE8BD_8FF0]);
        image.put(function(21), &[0xE1A0_000B]);
        image.call(function(21) + 4, function(23));

        let set_state = image.syscall(0x7C);
        image.put(set_state + 4, &[0x0353_0000]);
        image.call(set_state + 8, function(24));
        image.put(set_state + 12, &[NOP]);
        image.call(set_state + 16, function(25));

        image.put(DATA_ABORT + 8, &[STACK_TOP, TEXT + 0x400, TEXT + 0x460]);
        for index in 0..6 {
            image.put(TEXT + 0x400 + 0x10 * index, &[0xE352_0000]);
        }
        for (number, offset) in [(0x01, 20), (0x08, 20), (0x17, 12)] {
            image.call(image.syscall(number) + offset, function(number + 32));
        }
        for number in 0x29..=0x2D {
            image.call(image.syscall(number) + 12, function(number + 32));
        }

        image.put(MANAGER + (32 + 0x1D) * 8, &[0xFFF9_C000]);
        image.put(0xFFF9_C000, &[RODATA + 0x40]);
        image.put(TEXT + 0x500, &[0xE5D1_3034, 0xE153_0002]);
        image.put(TEXT + 0x540, &[0xE92D_40F8, NOP, 0xE351_0B1A, 0xE3A0_6000]);
        image.put(
            TEXT + 0x580,
            &[0xE92D_4FFF, NOP, NOP, NOP, 0xE3A0_5801, 0xE201_0EE3],
        );
        image.put(
            TEXT + 0x5C0,
            &[0xE92D_4FFF, NOP, NOP, NOP, 0x13A0_A401, 0x03A0_A601],
        );
        image
    }

    #[test]
    fn finds_everything() {
        let image = image();
        let mut found = Symbols::default();
        found.find(&image, &[0, HANDLER, 0, DATA_ABORT], STACK_TOP);
        let vectors = VECTORS + 0x100;
        let expected = Symbols {
            critical_section: 0xFFF9_9000,
            threads: 0xFFF9_B000,
            synchronization_mutex: 0xFFF9_A000,
            fcram: 0x1234_0000,
            interrupt_manager: MANAGER,
            is_development_unit: 0xFFF9_8000,
            lock: function(10),
            unlock: function(11),
            wait_for_mutex: function(24),
            wake_mutex_waiters: function(25),
            add_reference: function(8),
            process_by_handle: function(7),
            thread_by_handle: function(15),
            object_by_handle: function(9),
            create_handle: function(14),
            signal_event_object: function(12),
            wait_synchronization: function(13),
            adjust_thread: TEXT + 0x500,
            map_interrupt: function(16),
            signal_debug_event: function(4),
            query_memory: function(2),
            unmap_process_memory: function(18),
            check_state: function(19),
            list_blocks: function(20),
            map_blocks: function(21),
            clear_blocks: function(22),
            change_memory: function(23),
            allocate_pages: function(1),
            flush_data_cache: function(17) + 12,
            invalidate_instruction_cache: TEXT + 0x540,
            user_copy_start: TEXT + 0x400,
            user_copy_end: TEXT + 0x460,
            copy_from_user: TEXT + 0x400,
            copy_string_from_user: TEXT + 0x420,
            copy_to_user: TEXT + 0x430,
            copy_words_to_user: TEXT + 0x440,
            start_fpu: vectors + 0x24,
            reboot: vectors + 0x3C,
            core_barrier: function(3),
            unknown_syscall: function(5),
            postprocess_syscall: function(6),
            syscall_table: TABLE,
            control_memory: function(0x21),
            create_thread: function(0x28),
            create_event: function(0x37),
            handle_info: function(0x49),
            system_info: function(0x4A),
            process_info: function(0x4B),
            thread_info: function(0x4C),
            connect_to_port: function(0x4D),
            kernel_set_state: image.syscall(0x7C) + 4,
            exit_process: image.syscall(0x03),
            signal_event: image.syscall(0x18),
            close_handle: image.syscall(0x23),
            send_sync_request: image.syscall(0x32),
            break_process: image.syscall(0x3C),
            unmap_process_memory_call: image.syscall(0x72),
            terminate_process: image.syscall(0x76),
            fatal_error_patch: Patch {
                address: vectors + 4,
                instruction: branch(vectors + 4, vectors + 4 + 4 * 51),
            },
            map_sections: TEXT + 0x5C0,
            map_pages: TEXT + 0x580,
        };
        assert_eq!(found, expected);
    }

    #[test]
    fn hook_replaces_three_instructions() {
        let patches = Symbols::mmu_hook(0x1000, 0x7000_1234);
        assert_eq!(patches.map(|patch| patch.address), [0x1004, 0x1008, 0x100C]);
        assert_eq!(patches[2].instruction, 0x7000_1234);
    }
}
