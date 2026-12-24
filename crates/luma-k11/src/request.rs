// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! Requests to services that the extension answers or changes.

use crate::KernelVersion;
use crate::session::ServiceName;

pub const SRV: ServiceName = ServiceName::new(b"srv:");
const SRV_PM: ServiceName = ServiceName::new(b"srv:pm");
const CFG_U: ServiceName = ServiceName::new(b"cfg:u");
const CFG_S: ServiceName = ServiceName::new(b"cfg:s");
const CFG_I: ServiceName = ServiceName::new(b"cfg:i");
const NDM_U: ServiceName = ServiceName::new(b"ndm:u");
const ERR_F: ServiceName = ServiceName::new(b"err:f");
const MCU_RTC: ServiceName = ServiceName::new(b"mcu::RTC");

/// Kind of a request, by the header alone. [`Self::is_for`] has to confirm it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Request {
    /// `ndm` must not take the network away while Rosalina uses it. These are
    /// `EnterExclusiveState`, `LeaveExclusiveState`, `SuspendScheduler` and `ResumeScheduler`.
    Network,
    /// `ERRF:Throw`.
    FatalError,
    /// `CFG:GetConfigInfoBlk` or `CFG:SecureInfoGetRegion`.
    Locale,
    /// `SRV:GetServiceHandle`.
    GetServiceHandle,
    /// `SRV:PublishToSubscriber`.
    Publish,
    /// `APT:ReceiveParameter`.
    ReceiveParameter,
    /// `mcu::RTC:SetPowerLedPattern`.
    SetPowerLedPattern,
    /// `mcu::RTC:SetLedMasterBrightness`.
    SetLedBrightness,
}

impl Request {
    #[doc(alias = "isInterceptedCommand")]
    pub const fn new(header: u32) -> Option<Self> {
        Some(match header {
            0x1_0042 | 0x2_0002 | 0x8_0040 | 0x9_0000 => Self::Network,
            0x1_0800 => Self::FatalError,
            0x1_0082 | 0x2_0000 | 0x401_0082 | 0x402_0082 | 0x406_0000 | 0x801_0082
            | 0x802_0082 | 0x816_0000 => Self::Locale,
            0x5_0100 => Self::GetServiceHandle,
            0xC_0080 => Self::Publish,
            0xD_0080 => Self::ReceiveParameter,
            0x2E_0040 => Self::SetPowerLedPattern,
            0x30_0040 => Self::SetLedBrightness,
            _ => return None,
        })
    }

    /// Whether `service` understands `header` this way.
    pub fn is_for(self, header: u32, service: ServiceName, version: KernelVersion) -> bool {
        match self {
            Self::Network => service == NDM_U,
            Self::FatalError => service == ERR_F,
            Self::Locale => {
                service == CFG_I
                    || service == CFG_S && !matches!(header, 0x802_0082 | 0x816_0000)
                    || service == CFG_U && matches!(header, 0x1_0082 | 0x2_0000)
            }
            Self::GetServiceHandle => service == SRV || service == SRV_PM && version.minor() < 39,
            Self::Publish => service == SRV,
            Self::ReceiveParameter => service.starts_with(b"APT:"),
            Self::SetPowerLedPattern | Self::SetLedBrightness => service == MCU_RTC,
        }
    }
}

/// Header of a response to `header` that only has a result code.
pub const fn empty_response(header: u32) -> u32 {
    header & 0xFFFF_0000 | 0x40
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cfg_ports_have_their_own_commands() {
        let expected = [
            (0x1_0082, "usi"),
            (0x2_0000, "usi"),
            (0x401_0082, "si"),
            (0x402_0082, "si"),
            (0x406_0000, "si"),
            (0x801_0082, "si"),
            (0x802_0082, "i"),
            (0x816_0000, "i"),
        ];
        for (header, ports) in expected {
            let request = Request::new(header).unwrap();
            assert_eq!(request, Request::Locale);
            for (name, port) in [(CFG_U, 'u'), (CFG_S, 's'), (CFG_I, 'i'), (SRV, '-')] {
                let is_for = request.is_for(header, name, KernelVersion(0));
                assert_eq!(is_for, ports.contains(port), "{header:#x} {port}");
            }
        }
    }

    #[test]
    fn service_manager_port_of_old_versions() {
        let request = Request::new(0x5_0100).unwrap();
        assert!(request.is_for(0x5_0100, SRV_PM, KernelVersion(38 << 16)));
        assert!(!request.is_for(0x5_0100, SRV_PM, KernelVersion(39 << 16)));
        assert!(request.is_for(0x5_0100, SRV, KernelVersion(39 << 16)));
    }

    #[test]
    fn other_requests_pass() {
        assert_eq!(Request::new(0x1_0002), None);
        assert_eq!(Request::new(0), None);
        assert_eq!(empty_response(0x9_0000), 0x9_0040);
    }
}
