// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! Which threads stop, and how.

use luma_abi::svc::RosalinaState;

/// Bits of [`crate::objects::Thread::scheduling_mask`] that keep a thread from running.
pub mod lock_bit {
    /// `ControlProcess` with `ScheduleThreads`.
    pub const PROCESS: u8 = 0x20;
    pub const ROSALINA: u8 = 0x40;
    pub const DEBUG: u8 = 0x80;
}

/// Whether the scheduling state says that the thread is ending.
pub const fn is_terminating(scheduling_mask: u8) -> bool {
    scheduling_mask & 0xF == 2
}

const SYSTEM_MODULES: u32 = 0x0004_0130;

/// Whether Rosalina stops the threads of `title` with `groups`. Only the first group that is set
/// counts. The caller has to leave out the system modules in the firmware.
#[doc(alias = "rosalinaThreadLockPredicate")]
pub const fn is_in_group(title: u64, groups: RosalinaState) -> bool {
    let is_module = (title >> 32) as u32 == SYSTEM_MODULES;
    // Without the bits for the New 3DS and for SAFE_MODE.
    let module = title as u32 & !0xF000_0001;
    if groups.contains(RosalinaState::LOCK_APPLICATIONS) {
        // All but system modules, and of these dsp and csnd.
        !is_module || matches!(module, 0x1A02 | 0x2702)
    } else if groups.contains(RosalinaState::LOCK_GSP) {
        is_module && module == 0x1C02
    } else if groups.contains(RosalinaState::LOCK_INPUT) {
        // hid and ir.
        is_module && matches!(module, 0x1D02 | 0x3302)
    } else {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups() {
        let module = |low: u32| 0x0004_0130 << 32 | low as u64;
        let applications = RosalinaState::LOCK_APPLICATIONS;
        assert!(is_in_group(0x0004_0000_0003_0800, applications));
        assert!(is_in_group(module(0x1A02), applications));
        assert!(is_in_group(module(0x2000_2703), applications));
        assert!(!is_in_group(
            module(0x1D02),
            applications | RosalinaState::LOCK_INPUT
        ));
        assert!(is_in_group(module(0x1D02), RosalinaState::LOCK_INPUT));
        assert!(is_in_group(module(0x2000_3302), RosalinaState::LOCK_INPUT));
        assert!(is_in_group(module(0x1C02), RosalinaState::LOCK_GSP));
        assert!(!is_in_group(0x0004_0000_0000_1C02, RosalinaState::LOCK_GSP));
        assert!(!is_in_group(module(0x1C02), RosalinaState::NETWORK));
    }
}
