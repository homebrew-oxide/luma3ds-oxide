// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! Numbers and arguments of the supervisor calls that the kernel extension adds or extends.
//!
//! Homebrew uses them too, so none of these values may ever change.

use bitflags::bitflags;

/// Numbers of the added calls.
pub mod number {
    /// Runs a function in supervisor mode with up to three arguments.
    #[doc(alias("svcCustomBackdoor", "CustomBackdoor"))]
    pub const CUSTOM_BACKDOOR: u32 = 0x80;

    #[doc(alias("svcConvertVAToPA", "convertVAToPA"))]
    pub const CONVERT_VA_TO_PA: u32 = 0x90;
    #[doc(alias = "svcFlushDataCacheRange")]
    pub const FLUSH_DATA_CACHE_RANGE: u32 = 0x91;
    #[doc(alias = "svcFlushEntireDataCache")]
    pub const FLUSH_ENTIRE_DATA_CACHE: u32 = 0x92;
    #[doc(alias = "svcInvalidateInstructionCacheRange")]
    pub const INVALIDATE_INSTRUCTION_CACHE_RANGE: u32 = 0x93;
    #[doc(alias = "svcInvalidateEntireInstructionCache")]
    pub const INVALIDATE_ENTIRE_INSTRUCTION_CACHE: u32 = 0x94;

    /// See [`super::MAP_PROCESS_MEMORY_EX_MAGIC`].
    #[doc(alias = "svcMapProcessMemoryEx")]
    pub const MAP_PROCESS_MEMORY_EX: u32 = 0xA0;
    #[doc(alias = "svcUnmapProcessMemoryEx")]
    pub const UNMAP_PROCESS_MEMORY_EX: u32 = 0xA1;
    #[doc(alias = "svcControlMemoryEx")]
    pub const CONTROL_MEMORY_EX: u32 = 0xA2;
    #[doc(alias = "svcControlMemoryUnsafe")]
    pub const CONTROL_MEMORY_UNSAFE: u32 = 0xA3;

    /// Takes a [`super::ServiceOperation`].
    #[doc(alias = "svcControlService")]
    pub const CONTROL_SERVICE: u32 = 0xB0;
    #[doc(alias = "svcCopyHandle")]
    pub const COPY_HANDLE: u32 = 0xB1;
    #[doc(alias = "svcTranslateHandle")]
    pub const TRANSLATE_HANDLE: u32 = 0xB2;
    /// Takes a [`super::ProcessOperation`].
    #[doc(alias = "svcControlProcess")]
    pub const CONTROL_PROCESS: u32 = 0xB3;
}

/// Calls of the kernel that the extension replaces.
pub mod hooked {
    pub const CONTROL_MEMORY: u32 = 0x01;
    pub const EXIT_PROCESS: u32 = 0x03;
    /// Only on the New 3DS.
    pub const CREATE_THREAD: u32 = 0x08;
    pub const GET_HANDLE_INFO: u32 = 0x29;
    pub const GET_SYSTEM_INFO: u32 = 0x2A;
    pub const GET_PROCESS_INFO: u32 = 0x2B;
    pub const GET_THREAD_INFO: u32 = 0x2C;
    pub const CONNECT_TO_PORT: u32 = 0x2D;
    pub const SEND_SYNC_REQUEST: u32 = 0x32;
    pub const BREAK: u32 = 0x3C;
    pub const SET_GPU_PROT: u32 = 0x59;
    pub const SET_WIFI_ENABLED: u32 = 0x5A;
    pub const TERMINATE_PROCESS: u32 = 0x76;
    pub const BACKDOOR: u32 = 0x7B;
    pub const KERNEL_SET_STATE: u32 = 0x7C;
}

/// First register of [`number::MAP_PROCESS_MEMORY_EX`] when the flags are in `r5` and the target
/// process in `r6`. Without it `r0` holds the target process and there are no flags.
pub const MAP_PROCESS_MEMORY_EX_MAGIC: u32 = 0xFFFF_FFF2;

/// Set in the processor of a new thread that must stay on the core that it asks for.
#[doc(alias(
    "AFFINITY_DISABLE_THREAD_REDIRECTION",
    "AFFINITY_ALLOW_THREAD_REDIRECTION"
))]
pub const NO_THREAD_REDIRECTION: i32 = 0x40;

bitflags! {
    #[doc(alias = "MapExFlags")]
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
    pub struct MapFlags: u32 {
        /// Maps the memory as private and not as shared.
        #[doc(alias = "MAPEXFLAGS_PRIVATE")]
        const PRIVATE = 1 << 0;
    }
}

#[doc(alias = "ServiceOp")]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum ServiceOperation {
    /// Gives a client session of the service or port with this name.
    #[doc(alias = "SERVICEOP_STEAL_CLIENT_SESSION")]
    StealClientSession = 0,
    /// Gives the name of the service or port that a session belongs to, at most 12 bytes with the
    /// zero at the end.
    #[doc(alias = "SERVICEOP_GET_NAME")]
    GetName = 1,
}

impl ServiceOperation {
    pub const fn from_raw(value: u32) -> Option<Self> {
        match value {
            0 => Some(Self::StealClientSession),
            1 => Some(Self::GetName),
            _ => None,
        }
    }
}

#[doc(alias = "ProcessOp")]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum ProcessOperation {
    /// Lists the handles of a process and returns their number. The second argument is a class
    /// token, or zero for all of them.
    #[doc(alias = "PROCESSOP_GET_ALL_HANDLES")]
    GetAllHandles = 0,
    /// Makes all memory readable, writable and executable, in the MMU table only.
    #[doc(alias = "PROCESSOP_SET_MMU_TO_RWX")]
    SetMmuToRwx = 1,
    /// Gives an event that is signaled when the memory layout of the current process changes.
    #[doc(alias = "PROCESSOP_GET_ON_MEMORY_CHANGE_EVENT")]
    GetOnMemoryChangeEvent = 2,
    /// Signals the plugin loader when the process exits.
    #[doc(alias = "PROCESSOP_SIGNAL_ON_EXIT")]
    SignalOnExit = 3,
    #[doc(alias = "PROCESSOP_GET_PA_FROM_VA")]
    GetPhysicalAddress = 4,
    /// Stops or continues the threads. The arguments are zero to continue, and a function in
    /// kernel memory that picks the threads, or zero for all.
    #[doc(alias = "PROCESSOP_SCHEDULE_THREADS")]
    ScheduleThreads = 5,
}

impl ProcessOperation {
    pub const fn from_raw(value: u32) -> Option<Self> {
        Some(match value {
            0 => Self::GetAllHandles,
            1 => Self::SetMmuToRwx,
            2 => Self::GetOnMemoryChangeEvent,
            3 => Self::SignalOnExit,
            4 => Self::GetPhysicalAddress,
            5 => Self::ScheduleThreads,
            _ => return None,
        })
    }
}

/// Added types of `GetSystemInfo`.
pub mod system_info_type {
    /// Takes a [`super::SystemInfo`].
    pub const CFW: u32 = 0x1_0000;
    /// Takes a [`super::New3dsInfo`].
    pub const NEW_3DS: u32 = 0x1_0001;
    /// Parameter 0 gives TTBCR, and `n` the first MMU table of core `n - 1`.
    pub const MMU: u32 = 0x1_0002;
    /// Always returns 1. Homebrew uses it to find out that it does not run in Citra.
    pub const EMULATOR: u32 = 0x2_0000;
}

/// Parameters of [`system_info_type::CFW`].
///
/// Programs can rely on the version, the commit and [`Self::IS_RELEASE`] only.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(transparent)]
pub struct SystemInfo(pub u32);

impl SystemInfo {
    /// Major, minor and build number in the three highest bytes of a `u32`.
    pub const VERSION: Self = Self(0x0);
    pub const COMMIT_HASH: Self = Self(0x1);
    /// Major number in the high half of a `u32`.
    pub const CONFIG_FORMAT_VERSION: Self = Self(0x2);
    pub const OPTIONS: Self = Self(0x3);
    pub const MULTI_OPTIONS: Self = Self(0x4);
    pub const BOOT_OPTIONS: Self = Self(0x5);
    pub const SPLASH_DURATION: Self = Self(0x6);
    pub const VOLUME_OVERRIDE: Self = Self(0x7);
    pub const VOLUME_BALANCE: Self = Self(0x8);
    pub const LED_BRIGHTNESS_OVERRIDE: Self = Self(0x9);
    pub const MCU_FLAGS: Self = Self(0xA);
    pub const TWL_AUTOBOOT_TITLE: Self = Self(0x10);
    pub const AUTOBOOT_MEMORY_TYPE: Self = Self(0x11);
    pub const AUTOBOOT_USES_NS: Self = Self(0x12);
    /// Size of the APPLICATION memory region.
    pub const APPLICATION_MEMORY_SIZE: Self = Self(0x80);
    pub const HOMEBREW_TITLE: Self = Self(0x100);
    pub const MENU_COMBO: Self = Self(0x101);
    pub const TOP_TEMPERATURE: Self = Self(0x102);
    pub const TIME_ZONE_OFFSET: Self = Self(0x103);
    /// Value for red. [`Self::top_gamma`] knows the others.
    pub const TOP_GAMMA: Self = Self(0x104);
    pub const TOP_CONTRAST: Self = Self(0x105);
    pub const TOP_INVERT: Self = Self(0x107);
    pub const BOTTOM_TEMPERATURE: Self = Self(0x108);
    pub const BOTTOM_GAMMA: Self = Self(0x109);
    pub const BOTTOM_CONTRAST: Self = Self(0x10A);
    pub const BOTTOM_INVERT: Self = Self(0x10C);
    pub const PLUGIN_LOADER_FLAGS: Self = Self(0x180);
    pub const THREAD_REDIRECTION_DISABLED: Self = Self(0x181);
    pub const IS_RELEASE: Self = Self(0x200);
    pub const IS_NEW_3DS: Self = Self(0x201);
    pub const INITIALIZE_SD: Self = Self(0x202);
    pub const IS_SD_MODE: Self = Self(0x203);
    /// Size of the extension, and its physical address in the high half.
    pub const KERNEL_EXTENSION: Self = Self(0x300);
    pub const STOLEN_SYSTEM_MEMORY: Self = Self(0x301);
    /// First of 0x100 parameters. Each gives the eight bytes of the path from its offset on.
    pub const LAUNCHED_PATH: Self = Self(0x400);

    /// Parameter for one color channel: red, green, blue.
    pub const fn top_gamma(channel: u32) -> Self {
        Self::channel(Self::TOP_GAMMA, 0x110, channel)
    }

    pub const fn top_contrast(channel: u32) -> Self {
        Self::channel(Self::TOP_CONTRAST, 0x112, channel)
    }

    pub const fn bottom_gamma(channel: u32) -> Self {
        Self::channel(Self::BOTTOM_GAMMA, 0x114, channel)
    }

    pub const fn bottom_contrast(channel: u32) -> Self {
        Self::channel(Self::BOTTOM_CONTRAST, 0x116, channel)
    }

    /// Green and blue were added later, apart from red.
    const fn channel(red: Self, others: u32, channel: u32) -> Self {
        assert!(channel < 3);
        if channel == 0 {
            red
        } else {
            Self(others + channel - 1)
        }
    }
}

/// Parameters of [`system_info_type::NEW_3DS`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum New3dsInfo {
    /// Clock of the ARM11 in MHz.
    ClockRate = 0,
    /// Highest clock of the ARM11 in MHz.
    HigherClockRate = 1,
    L2CacheEnabled = 2,
}

/// Added types of `GetProcessInfo`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum ProcessInfo {
    /// Eight bytes, padded with zero bytes.
    Name = 0x1_0000,
    TitleId = 0x1_0001,
    TextSize = 0x1_0002,
    RodataSize = 0x1_0003,
    DataSize = 0x1_0004,
    TextAddress = 0x1_0005,
    RodataAddress = 0x1_0006,
    DataAddress = 0x1_0007,
    /// Physical address of the first MMU table.
    TranslationTableBase = 0x1_0008,
    /// Size of the MMU table, and its uncached address in the high half.
    MmuTable = 0x1_0009,
}

impl ProcessInfo {
    pub const fn from_raw(value: u32) -> Option<Self> {
        Some(match value {
            0x1_0000 => Self::Name,
            0x1_0001 => Self::TitleId,
            0x1_0002 => Self::TextSize,
            0x1_0003 => Self::RodataSize,
            0x1_0004 => Self::DataSize,
            0x1_0005 => Self::TextAddress,
            0x1_0006 => Self::RodataAddress,
            0x1_0007 => Self::DataAddress,
            0x1_0008 => Self::TranslationTableBase,
            0x1_0009 => Self::MmuTable,
            _ => return None,
        })
    }
}

/// Added type of `GetThreadInfo`: the address of the thread local storage.
pub const THREAD_INFO_LOCAL_STORAGE: u32 = 0x1_0000;

/// Added types of `GetHandleInfo`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum HandleInfo {
    /// Context ID of a process, or of the process of a debug handle. -1 for other handles.
    ContextId = 0x1_0000,
    ClassToken = 0x1_0001,
    /// A new handle for the process that owns the object.
    Owner = 0x1_0002,
}

impl HandleInfo {
    pub const fn from_raw(value: u32) -> Option<Self> {
        match value {
            0x1_0000 => Some(Self::ContextId),
            0x1_0001 => Some(Self::ClassToken),
            0x1_0002 => Some(Self::Owner),
            _ => None,
        }
    }
}

/// Added types of `KernelSetState`. Only system modules of Luma3DS use them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum KernelState {
    /// Flips bits of the state of Rosalina. See [`RosalinaState`].
    ToggleRosalinaState = 0x1_0000,
    /// Sets language and region of a title: packed attributes, low and high half of the title ID.
    SetTitleLocale = 0x1_0001,
    /// Process ID, whether to turn it on, and the address of a mask with 256 bits.
    SetSyscallDebugEventMask = 0x1_0002,
    EnableMonitorModeDebugging = 0x1_0003,
    /// Number of the watchpoint.
    DisableWatchpoint = 0x1_0004,
    /// Address, control register and context ID.
    SetWatchpoint0 = 0x1_0005,
    /// Address, control register and context ID.
    SetWatchpoint1 = 0x1_0006,
    /// Handle of the event that tells the plugin loader about changes. Only the first call counts.
    SetPluginEvent = 0x1_0007,
    SetLedBrightnessOverride = 0x1_0008,
    /// Not zero to keep threads of applications on their own core.
    DisableThreadRedirection = 0x1_0080,
}

impl KernelState {
    pub const fn from_raw(value: u32) -> Option<Self> {
        Some(match value {
            0x1_0000 => Self::ToggleRosalinaState,
            0x1_0001 => Self::SetTitleLocale,
            0x1_0002 => Self::SetSyscallDebugEventMask,
            0x1_0003 => Self::EnableMonitorModeDebugging,
            0x1_0004 => Self::DisableWatchpoint,
            0x1_0005 => Self::SetWatchpoint0,
            0x1_0006 => Self::SetWatchpoint1,
            0x1_0007 => Self::SetPluginEvent,
            0x1_0008 => Self::SetLedBrightnessOverride,
            0x1_0080 => Self::DisableThreadRedirection,
            _ => return None,
        })
    }
}

bitflags! {
    /// Which threads Rosalina holds, and what else it has running.
    #[doc(alias = "rosalinaState")]
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
    pub struct RosalinaState: u32 {
        /// Threads of applications, applets, `dsp`, `csnd` and others.
        const LOCK_APPLICATIONS = 1 << 0;
        const LOCK_GSP = 1 << 1;
        /// Threads of `hid` and `ir`.
        const LOCK_INPUT = 1 << 2;
        const NETWORK = 1 << 4;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn color_channels() {
        assert_eq!(SystemInfo::top_gamma(0).0, 0x104);
        assert_eq!(SystemInfo::top_gamma(2).0, 0x111);
        assert_eq!(SystemInfo::top_contrast(1).0, 0x112);
        assert_eq!(SystemInfo::bottom_gamma(1).0, 0x114);
        assert_eq!(SystemInfo::bottom_contrast(2).0, 0x117);
    }

    #[test]
    fn numbers_convert_both_ways() {
        for value in 0..6 {
            assert_eq!(ProcessOperation::from_raw(value).unwrap() as u32, value);
        }
        for value in 0x1_0000..0x1_000A {
            assert_eq!(ProcessInfo::from_raw(value).unwrap() as u32, value);
        }
        for value in (0x1_0000..0x1_0009).chain([0x1_0080]) {
            assert_eq!(KernelState::from_raw(value).unwrap() as u32, value);
        }
        for value in 0x1_0000..0x1_0003 {
            assert_eq!(HandleInfo::from_raw(value).unwrap() as u32, value);
        }
        assert_eq!(ProcessOperation::from_raw(6), None);
        assert_eq!(ProcessInfo::from_raw(0x1_000A), None);
    }
}
