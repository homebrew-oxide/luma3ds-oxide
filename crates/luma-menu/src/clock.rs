// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2021 Aurora Wright, TuxSH
//! Sets the clock of the console, also with the time from the internet.

use core::net::{Ipv4Addr, SocketAddrV4};

use ctru_services::cfgu::Cfg;
use ctru_services::hid::Keys;
use ctru_services::ptmsets::PtmSets;
use ctru_services::ptmsysm::PtmSysm;
use ctru_services::soc::{
    AddressFamily, Linger, MessageFlags, Protocol, SOL_SOCKET, SocketOption, SocketType,
};
use ctru_sys::os::{self, SYSCLOCK_ARM11};
use ctru_sys::{Horizon, Result, ResultCode, svc};

use crate::canvas::{Canvas, Color, SPACING_Y};
use crate::miscellaneous::{self, TITLE};
use crate::network::{Network, socket_code};
use crate::overlay::Overlay;
use crate::{input, settings, system};

/// Milliseconds from the start of 1900, where the system and NTP start to count, to that of 2000.
#[doc(alias = "MSEC_DELTA_1900_2000")]
const YEAR_2000: u64 = 3_155_673_600_000;
const TICKS_PER_SECOND: u64 = SYSCLOCK_ARM11 as u64;

/// A time, and when it was right.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Timestamp {
    /// Milliseconds since the start of 1900.
    time: u64,
    tick: u64,
}

impl Timestamp {
    /// Milliseconds from the start of 2000 until now.
    fn now(self) -> i64 {
        let elapsed = 1000 * (svc::system_tick() - self.tick) / TICKS_PER_SECOND;
        self.time.wrapping_add(elapsed).wrapping_sub(YEAR_2000) as i64
    }
}

const PACKET_SIZE: usize = 48;

/// Asks a server for the time in UTC.
#[doc(alias = "ntpGetTimeStamp")]
fn fetch_time() -> Result<Timestamp> {
    /// time.windows.com
    #[doc(alias = "NTP_IP")]
    const SERVER: SocketAddrV4 = SocketAddrV4::new(Ipv4Addr::new(51, 137, 137, 111), 123);
    /// Version 3 of the protocol, sent by a client.
    const REQUEST: u8 = 0x1B;
    const FAILED: ResultCode = ResultCode(-1);

    let network = Network::open()?;
    let socket = network
        .soc()
        .socket(AddressFamily::INET, SocketType::DATAGRAM, Protocol::IP)
        .map_err(socket_code)?;

    let mut packet = [0; PACKET_SIZE];
    packet[0] = REQUEST;
    let result = socket.connect(SERVER).and_then(|()| {
        let start = svc::system_tick();
        socket.send(&packet, MessageFlags::empty())?;
        socket.receive(&mut packet, MessageFlags::empty())?;
        Ok(svc::system_tick() - start)
    });
    let timestamp = result.map(|round_trip| Timestamp {
        time: received_time(&packet, round_trip),
        tick: svc::system_tick(),
    });
    let linger = Linger { on: 1, seconds: 0 };
    let _ = socket.set_option(SOL_SOCKET, SocketOption::SO_LINGER.0, &[linger]);
    timestamp.map_err(|_| FAILED)
}

/// Milliseconds since the start of 1900 that a packet tells. It took half of `round_trip` to arrive.
fn received_time(packet: &[u8; PACKET_SIZE], round_trip: u64) -> u64 {
    /// When the server has sent the packet: seconds and their fraction, 32 bits each.
    const SENT: usize = 40;

    let word = |offset| {
        let bytes = packet.iter().skip(offset).take(4);
        bytes.fold(0, |word, &byte| word << 8 | u64::from(byte))
    };
    let sent = 1_000_000 * word(SENT) + ((1_000_000 * word(SENT + 4)) >> 32);
    let delay = 1_000_000 * round_trip / (2 * TICKS_PER_SECOND);
    (sent + delay + 500) / 1000
}

/// The next full second, or this one if it has just begun. Takes and returns milliseconds.
const fn next_second(time: i64) -> i64 {
    match time % 1000 {
        0 => time,
        rest => time + 1000 - rest,
    }
}

/// The services that keep the time.
struct Clock {
    ptm: PtmSysm<Horizon>,
    sets: PtmSets<Horizon>,
    cfg: Cfg<Horizon>,
}

impl Clock {
    fn open() -> Result<Self> {
        let srv = &system::get().srv;
        Ok(Self {
            ptm: PtmSysm::open(srv)?,
            sets: PtmSets::open(srv)?,
            cfg: Cfg::open(srv)?,
        })
    }

    /// Sets the time that programs see. The hardware goes on as it is.
    #[doc(alias = "ntpSetTimeDate")]
    fn set(&self, timestamp: Timestamp) -> Result {
        let now = timestamp.now();
        self.ptm.set_user_time(now)?;
        self.sets.set_system_time(now)
    }

    /// Moves the difference between the time that programs see and that of the hardware into the
    /// hardware.
    #[doc(alias = "ntpNullifyUserTimeOffset")]
    fn clear_offset(&self) -> Result {
        /// Difference in milliseconds, for programs and for the system.
        const OFFSETS: [u32; 2] = [0x3_0001, 0x3_0002];

        let timestamp = Timestamp {
            time: os::time(),
            tick: svc::system_tick(),
        };
        for block in OFFSETS {
            self.cfg.set_config_info_blk4(block, &[0; 8])?;
        }
        self.cfg.update_config_savegame()?;

        // The hardware only counts whole seconds, so this one is over up to a second early.
        let now = timestamp.now();
        self.ptm.set_rtc_time(next_second(now))
    }
}

#[doc(alias = "MiscellaneousMenu_NullifyUserTimeOffset")]
pub(crate) fn clear_offset(overlay: &Overlay) {
    match Clock::open().and_then(|clock| clock.clear_offset()) {
        Ok(()) => miscellaneous::show_text(
            overlay,
            "Operation succeeded.\n\nPlease reboot to finalize the changes.",
        ),
        Err(code) => miscellaneous::show_failure(overlay, code),
    }
}

/// Difference to UTC as the page changes it. Both numbers go around.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Offset {
    /// Counted from [`Self::FIRST_HOUR`].
    hours: i32,
    minutes: i32,
}

impl Offset {
    const FIRST_HOUR: i32 = -12;
    /// The last one is +14.
    const HOURS: i32 = 27;

    /// Takes the offset in minutes.
    const fn new(offset: i32) -> Self {
        let minutes = offset - 60 * Self::FIRST_HOUR;
        Self {
            hours: minutes / 60,
            minutes: minutes % 60,
        }
    }

    const fn hour(self) -> i32 {
        self.hours + Self::FIRST_HOUR
    }

    const fn in_minutes(self) -> i32 {
        60 * self.hour() + self.minutes
    }

    fn press(&mut self, pressed: Keys) {
        if pressed.intersects(Keys::LEFT) {
            self.hours = (Self::HOURS + self.hours - 1) % Self::HOURS;
        }
        if pressed.intersects(Keys::RIGHT) {
            self.hours = (self.hours + 1) % Self::HOURS;
        }
        if pressed.intersects(Keys::UP) {
            self.minutes = (self.minutes + 1) % 60;
        }
        if pressed.intersects(Keys::DOWN) {
            self.minutes = (60 + self.minutes - 1) % 60;
        }
    }
}

#[doc(alias = "MiscellaneousMenu_UpdateTimeDateNtp")]
pub(crate) fn update(overlay: &Overlay) {
    let offset = Offset::new(settings::time_zone_offset().into());
    update_with(overlay, offset, |offset| {
        let offset = offset.in_minutes();
        settings::set_time_zone_offset(offset as i16);
        if !system::get().has_service("soc:U") {
            return None;
        }
        Some(fetch_time().and_then(|mut timestamp| {
            let offset = i64::from(offset) * 60 * 1000;
            timestamp.time = timestamp.time.wrapping_add_signed(offset);
            Clock::open()?.set(timestamp)
        }))
    });
}

/// `set` returns `None` if the service for the network is not there yet.
fn update_with(overlay: &Overlay, mut offset: Offset, set: impl FnOnce(Offset) -> Option<Result>) {
    let draw_offset = |canvas: &mut Canvas, offset: Offset, minutes: &dyn core::fmt::Display| {
        canvas.print(10, 10, Color::TITLE, TITLE);
        let sign = if offset.hour() < 0 { '-' } else { '+' };
        let hour = offset.hour().abs();
        let text = format_args!("Current UTC offset:  {sign}{hour:02}{minutes}");
        canvas.print(10, 30, Color::WHITE, text)
    };
    let mut y = 0;
    let pressed = loop {
        overlay.draw(|canvas| {
            let minutes = format_args!("{:02}", offset.minutes);
            y = draw_offset(canvas, offset, &minutes) + SPACING_Y;
            let help = "Use DPAD Left/Right to change hour offset.\n\
                        Use DPAD Up/Down to change minute offset.\n\
                        Press A when done.";
            y = canvas.print(10, y, Color::WHITE, help) + 3 * SPACING_Y;
        });
        let pressed = input::wait();
        offset.press(pressed);
        if pressed.intersects(Keys::A | Keys::B) || system::should_close() {
            break pressed;
        }
    };
    if pressed.contains(Keys::B) {
        return;
    }
    let result = set(offset);
    overlay.show(|canvas| {
        draw_offset(canvas, offset, &"");
        match result {
            None => {
                let text = "Can't sync time/date before the system\nhas finished loading.";
                canvas.print(10, y, Color::WHITE, text);
            }
            Some(Ok(())) => {
                canvas.print(10, y, Color::WHITE, "Time/date updated successfully.");
            }
            Some(Err(code)) => {
                let text = format_args!("Operation failed ({:08x}).", code.0);
                canvas.print(10, y, Color::WHITE, text);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{Hash, assert_page};

    #[test]
    fn pages_look_like_the_original() {
        let check = |name, offset, result: Option<Result>, expected| {
            assert_page(name, |overlay| {
                update_with(overlay, Offset::new(offset), |offset| {
                    assert_eq!(offset.in_minutes(), expected);
                    result
                });
            });
        };
        check("time", 0, Some(Ok(())), -60);
        check("time_too_early", 14 * 60 + 59, None, -12 * 60);
        check(
            "time_failed",
            -12 * 60,
            Some(Err(ResultCode(-1))),
            14 * 60 + 59,
        );
    }

    #[test]
    fn reads_the_time_of_a_packet() {
        let mut packet = [0; PACKET_SIZE];
        // 2026-01-02 03:04:05.6 in seconds since 1900.
        packet[40..44].copy_from_slice(&3_976_311_845_u32.to_be_bytes());
        packet[44..].copy_from_slice(&0x9999_999A_u32.to_be_bytes());
        // One second there and back.
        let time = received_time(&packet, TICKS_PER_SECOND);
        assert_eq!(time, 3_976_311_846_100);
        assert_eq!(received_time(&[0; PACKET_SIZE], 0), 0);
    }

    #[test]
    fn reads_packets_like_the_original() {
        let (mut seed, mut hash) = (7_u32, Hash::default());
        let mut random = || {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            seed >> 16
        };
        for index in 0..1000 {
            let mut packet = [0; PACKET_SIZE];
            for word in packet[40..].as_chunks_mut().0 {
                *word = (random() << 16 | random()).to_ne_bytes();
            }
            let round_trip = u64::from(random()) << if index % 4 == 0 { 16 } else { 0 };
            let time = received_time(&packet, round_trip);
            hash.add(time as u32);
            hash.add((time >> 32) as u32);
        }
        assert_eq!(hash.0, 0xE69D_9AE3);
    }

    #[test]
    fn sets_full_seconds() {
        assert_eq!(next_second(5000), 5000);
        assert_eq!(next_second(5001), 6000);
        assert_eq!(next_second(5999), 6000);
    }
}
