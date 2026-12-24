// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2020 Aurora Wright, TuxSH
//! The port `err:f`, where programs report errors that they cannot recover from.
//!
//! A report goes to a file and to the screen. After that the console restarts.

use core::fmt::{self, Display, Formatter, Write};

use ctru_ipc::Header;
use ctru_services::fs::ArchiveId;
use ctru_sys::os::{self, SYSCLOCK_ARM11};
use ctru_sys::thread::{Stack, StaticThread};
use ctru_sys::{Result, ResultCode, result, svc, tls};
use luma_abi::svc::ProcessInfo;
use luma_module::require;
use luma_module::services::{self, Handler, Message};

use crate::canvas::{Canvas, Color, SPACING_Y};
use crate::files::{self, LumaFile};
use crate::format::{CalendarTime, DateTime, Name};
use crate::memory::process_name;
use crate::overlay::Overlay;
use crate::tasks::SYSTEM_CORE;
use crate::{input, system};

const INVALID_REQUEST: ResultCode = ResultCode(0xD900_1830_u32 as i32);
const UNKNOWN_COMMAND: ResultCode = ResultCode(0xD900_182F_u32 as i32);

/// Longest text that a program can add to its reports.
const TEXT_SIZE: usize = 0x100;

static STACK: Stack<0xD00> = Stack::new();
static THREAD: StaticThread = StaticThread::new(&STACK);

#[doc(alias = "errDispCreateThread")]
pub fn start() {
    require(THREAD.start(55, SYSTEM_CORE, serve));
}

/// Waits until the thread has ended, see [`system::terminate`].
pub fn join() {
    THREAD.join_timeout(svc::WAIT_FOREVER);
}

#[doc(alias = "errDispThreadMain")]
fn serve() {
    // The stack has no room for these.
    static mut RECEIVED: [u32; TEXT_SIZE / 4] = [0; TEXT_SIZE / 4];
    static mut DISPLAY: ErrorDisplay = ErrorDisplay::new();

    tls::set_srv_non_blocking(true);
    let (received, display) = (&raw mut RECEIVED, &raw mut DISPLAY);
    // SAFETY: only this names the statics, and the thread starts once.
    #[allow(unsafe_code)]
    let (received, display) = unsafe { (&mut *received, &mut *display) };
    require(services::serve_port(
        c"err:f",
        system::get().termination_event(),
        bytemuck::cast_slice_mut(received),
        display,
    ));
}

struct ErrorDisplay {
    /// What the program wants to add to its reports, up to the first zero byte.
    #[doc(alias = "userString")]
    user_text: [u8; TEXT_SIZE],
    entry: Entry,
}

impl Handler for ErrorDisplay {
    #[doc(alias = "ERRF_HandleCommands")]
    fn request(
        &mut self,
        Message {
            words, received, ..
        }: Message<'_>,
    ) {
        const THROW: u16 = 1;
        const SET_USER_STRING: u16 = 2;

        let command = Header(words[0]).command();
        let (command, code) = match command {
            THROW => {
                self.report(words);
                (command, ResultCode::SUCCESS)
            }
            SET_USER_STRING => match self.set_user_text(words, received) {
                Ok(()) => (command, ResultCode::SUCCESS),
                Err(code) => (0, code),
            },
            _ => (0, UNKNOWN_COMMAND),
        };
        words[0] = Header::new(command, 1, 0).0;
        words[1] = code.0 as u32;
    }
}

impl ErrorDisplay {
    const fn new() -> Self {
        Self {
            user_text: [0; TEXT_SIZE],
            entry: Entry {
                bytes: [0; _],
                len: 0,
            },
        }
    }

    fn set_user_text(&mut self, words: &[u32; 64], received: &[u8]) -> Result {
        if words[0] != Header::new(2, 1, 2).0 || words[2] & 0x3C0F != 2 {
            return Err(INVALID_REQUEST);
        }
        let size = (words[2] >> 14) as usize;
        self.user_text = [0; TEXT_SIZE];
        self.user_text[..size].copy_from_slice(&received[..size]);
        Ok(())
    }

    /// Only returns if the screen does not show the error.
    #[inline(never)]
    fn report(&mut self, words: &[u32; 64]) {
        let report = Report::new(FatalError::new(words));
        // The user still has to know about the error.
        let _ = self.save(&report);
        if report.error.kind != kind::LOG_ONLY && !system::should_close() {
            let overlay = Overlay::open();
            match &overlay {
                Some(overlay) => show(overlay, &report),
                // The program and its image stay as they are without the memory for the overlay.
                None => {
                    input::wait();
                }
            }
            reboot();
        }
    }

    /// Adds the report to the file.
    #[doc(alias = "ERRF_SaveErrorToFile")]
    #[inline(never)]
    fn save(&mut self, report: &Report<'_>) -> Result {
        let is_writable = match report.error.kind {
            kind::CARD_REMOVED => false,
            kind::NAND_DAMAGED => files::archive() == ArchiveId::SDMC,
            _ => true,
        };
        if !is_writable {
            return Ok(());
        }
        let uptime = 1000 * svc::system_tick() / u64::from(SYSCLOCK_ARM11);
        self.entry.fill(report, &self.user_text, os::time(), uptime);
        let mut file = LumaFile::create("/luma/errdisp.txt")?;
        file.seek(file.size()?);
        file.write(self.entry.as_bytes())
    }
}

fn reboot() -> ! {
    const REBOOT: u32 = 7;

    // SAFETY: this kind takes no parameters. Nothing goes on after it.
    #[allow(unsafe_code)]
    let result = unsafe { svc::kernel_set_state(REBOOT, [0; 3]) };
    require(result);
    loop {
        svc::sleep_thread(i64::MAX);
    }
}

#[doc(alias = "ERRF_ErrType")]
mod kind {
    pub const GENERIC: u8 = 0;
    pub const NAND_DAMAGED: u8 = 1;
    pub const CARD_REMOVED: u8 = 2;
    pub const EXCEPTION: u8 = 3;
    pub const FAILURE: u8 = 4;
    /// Neither shows the error nor restarts the console.
    pub const LOG_ONLY: u8 = 5;
}

#[doc(alias = "ERRF_FatalErrInfo")]
struct FatalError<'a> {
    kind: u8,
    code: ResultCode,
    address: u32,
    process: u32,
    /// An exception with its registers, or a text.
    data: &'a [u32; 24],
}

impl<'a> FatalError<'a> {
    /// Takes the error out of a request. Codes of the file system tell what is broken.
    #[doc(alias = "ERRF_PreprocessErrInfo")]
    fn new(words: &'a [u32; 64]) -> Self {
        // The words between are revisions and title IDs.
        let &[_, kind, code, address, process, ..] = words;
        let mut this = Self {
            kind: kind as u8,
            code: ResultCode(code as i32),
            address,
            process,
            data: bytemuck::from_bytes(bytemuck::cast_slice(&words[9..33])),
        };
        let code = this.code;
        if code.module() == result::module::FS {
            // The module of Nintendo expects two errors in a row for a removed card. One will do.
            let (kind, module) = match code.description() {
                0x08C..=0x0A9 | 0x122..=0x13F => (kind::CARD_REMOVED, result::module::CARD),
                0x0AA..=0x0B3 => (kind::CARD_REMOVED, result::module::SDMC),
                0x399 => (kind::NAND_DAMAGED, code.module()),
                _ => (this.kind, code.module()),
            };
            this.kind = kind;
            this.code = ResultCode::new(code.level(), code.summary(), module, code.description());
        }
        this
    }
}

struct Process {
    name: [u8; 8],
    title: u64,
}

impl Process {
    fn find(id: u32) -> Option<Self> {
        let process = svc::open_process(id).ok()?;
        let title = luma_svc::process_info(process.raw(), ProcessInfo::TitleId);
        Some(Self {
            name: process_name(process.raw()).unwrap_or_default(),
            title: title.unwrap_or_default() as u64,
        })
    }
}

/// The text about an error.
struct Report<'a> {
    error: FatalError<'a>,
    /// The process that reports the error, if it still exists.
    process: Option<Process>,
}

impl<'a> Report<'a> {
    fn new(error: FatalError<'a>) -> Self {
        let process = Process::find(error.process);
        Self { error, process }
    }

    #[doc(alias = "ERRF_FormatGenericInfo")]
    fn write_source(&self, f: &mut Formatter<'_>, kind: impl Display) -> fmt::Result {
        let id = self.error.process;
        write!(f, "Error type:       {kind}\n\nProcess ID:       {id}\n")?;
        if let Some(Process { name, title }) = &self.process {
            writeln!(f, "Process name:     {}", Name(name))?;
            writeln!(f, "Process title ID: {title:016x}")?;
        }
        f.write_char('\n')
    }

    #[doc(alias = "ERRF_FormatRegisterDump")]
    fn write_exception(&self, f: &mut Formatter<'_>) -> fmt::Result {
        const GAP: &str = "          ";
        const NAMES: [&str; 17] = [
            "r0", "r1", "r2", "r3", "r4", "r5", "r6", "r7", "r8", "r9", "r10", "r11", "r12", "sp",
            "lr", "pc", "cpsr",
        ];

        let &[kind, fsr, far, fpexc, fpinst, fpinst2, ref registers @ ..] = self.error.data;
        let kind = kind as u8;
        let name = match kind {
            0 => "prefetch abort",
            1 => "data abort",
            2 => "undefined instruction",
            3 => "VFP",
            _ => "invalid",
        };
        self.write_source(f, format_args!("exception ({name})"))?;

        for (index, (name, value)) in NAMES.iter().zip(registers).enumerate() {
            let end = match index {
                16 => "",
                _ if index % 2 == 0 => GAP,
                _ => "\n",
            };
            write!(f, "{name:<9} {value:08x}{end}")?;
        }
        match kind {
            0 | 1 => write!(f, "{GAP}far       {far:08x}\nfsr       {fsr:08x}")?,
            3 => {
                writeln!(f, "{GAP}fpexc     {fpexc:08x}")?;
                write!(f, "fpinst    {fpinst:08x}{GAP}fpinst2   {fpinst2:08x}")?;
            }
            _ => {}
        }
        f.write_char('\n')
    }
}

impl Display for Report<'_> {
    #[doc(alias = "ERRF_FormatError")]
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        let error = &self.error;
        let code = error.code;
        match error.kind {
            kind::NAND_DAMAGED => f.write_str("The NAND chip has been damaged.\n"),
            kind::CARD_REMOVED => {
                let is_sd = code.module() == result::module::SDMC;
                let medium = if is_sd { "SD card" } else { "cartridge" };
                writeln!(f, "The {medium} was removed.")
            }
            kind::GENERIC | kind::LOG_ONLY => {
                let is_log_only = error.kind == kind::LOG_ONLY;
                let end = if is_log_only { " (log only)" } else { "" };
                self.write_source(f, format_args!("generic{end}"))?;
                writeln!(f, "Address:          0x{:08x}", error.address)?;
                writeln!(f, "Error code:       0x{:08x}", code.0)
            }
            kind::EXCEPTION => self.write_exception(f),
            kind::FAILURE => {
                self.write_source(f, "result failure")?;
                writeln!(f, "Error code:       0x{:08x}", code.0)?;
                let reason = Name(bytemuck::cast_slice(error.data));
                writeln!(f, "Reason:           {reason}")
            }
            _ => f.write_str("Invalid fatal error data.\n"),
        }
    }
}

#[doc(alias = "ERRF_DisplayError")]
fn draw(canvas: &mut Canvas, report: &Report<'_>) {
    canvas.print(10, 10, Color::RED, "An error occurred (ErrDisp)");
    let y = canvas.print(10, 30, Color::WHITE, format_args!("{report}\n"));
    let text = "Press any button to reboot.";
    canvas.print(10, y + SPACING_Y, Color::WHITE, text);
}

/// Shows the report until a key is pressed.
fn show(overlay: &Overlay, report: &Report<'_>) {
    let mut screen = overlay.lock();
    screen.clear();
    screen.flush();
    draw(&mut screen, report);
    screen.flush();
    screen.wait();
}

/// Text for the file, where every character is one byte like in [`Name`].
struct Entry {
    bytes: [u8; 0x400],
    len: usize,
}

impl Entry {
    fn as_bytes(&self) -> &[u8] {
        &self.bytes[..self.len]
    }

    fn fill(&mut self, report: &Report<'_>, user_text: &[u8], time: u64, uptime: u64) {
        self.len = 0;
        // There is a place for everything.
        let _ = self.write(report, user_text, time, uptime);
    }

    fn write(
        &mut self,
        report: &Report<'_>,
        user_text: &[u8],
        time: u64,
        uptime: u64,
    ) -> fmt::Result {
        let date = |time| DateTime {
            time: CalendarTime::new(time),
            is_file_name: false,
        };
        writeln!(self, "Reported on:      {}", date(time))?;
        writeln!(self, "System booted on: {}\n", date(time - uptime))?;
        write!(self, "{report}")?;
        if user_text[0] != 0 {
            writeln!(self, "\n{}", Name(user_text))?;
        }
        self.write_str("\n-------------------------------------\n\n")
    }
}

impl Write for Entry {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        for char in text.chars() {
            *self.bytes.get_mut(self.len).ok_or(fmt::Error)? = char as u8;
            self.len += 1;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    extern crate std;

    use super::*;
    use crate::testing::{Hash, assert_page};

    fn error(kind: u32, code: u32) -> [u32; 64] {
        let mut words = [0; 64];
        words[..5].copy_from_slice(&[0x1_0800, kind, code, 0x0012_3456, 17]);
        for (index, word) in words[9..33].iter_mut().enumerate() {
            *word = index as u32 * 0x0123_4567;
        }
        words
    }

    /// Compares the page and the text for the file, without the line that ends the text.
    #[track_caller]
    fn assert_report(name: &str, words: &[u32; 64], user_text: &[u8], size: usize, hash: u32) {
        const UPTIME: u64 = 1000 * 0x12_3456_789A / SYSCLOCK_ARM11 as u64;

        let process = (name != "error_no_process").then_some(Process {
            name: *b"eeeee\0\0\0",
            title: 4,
        });
        let report = Report {
            error: FatalError::new(words),
            process,
        };
        assert_page(name, |overlay| show(overlay, &report));
        let mut entry = ErrorDisplay::new().entry;
        entry.fill(&report, user_text, 3_991_234_567_890, UPTIME);
        let (text, end) = entry.as_bytes().split_at(size);
        let mut actual = Hash::default();
        text.iter().for_each(|&byte| actual.add(byte));
        assert_eq!(actual, Hash(hash), "{name}");
        assert_eq!(end, b"-------------------------------------\n\n");
    }

    #[test]
    fn reports_look_like_the_original() {
        let mut generic = error(0, 0xD8E0_7BF7);
        assert_report("error_generic", &generic, &[0], 244, 0xD913_C7C2);
        generic[4] = 0xBAD;
        assert_report("error_no_process", &generic, &[0], 187, 0xA2BF_70D3);
        assert_report("error_nand", &error(1, 0), &[0], 110, 0x11F8_E51E);
        let card = error(2, 0xC880_4464);
        assert_report("error_card", &card, &[0], 105, 0x96EA_49E2);
        let sd = error(0, 0xC880_44AA);
        assert_report("error_sd", &sd, &[0], 103, 0x5CE8_2BC8);
        assert_report("error_invalid", &error(6, 0), b"abcde", 111, 0xA7A1_AB39);
        let log = error(5, 0xE0A0_CC08);
        assert_report("error_log", &log, b"abcde\0g", 262, 0x7C40_9883);
        let mut failure = error(4, 0xE0A0_CC08);
        let message: [u8; 0x60] = core::array::from_fn(|index| match index % 16 {
            15 => 0xF8,
            _ => b'0' + index as u8 % 60,
        });
        failure[9..33].copy_from_slice(&bytemuck::cast::<_, [u32; 24]>(message));
        assert_report("error_failure", &failure, b"abcde", 344, 0x3DC2_994F);
    }

    #[test]
    fn exceptions_look_like_the_original() {
        let text: [u8; TEXT_SIZE] = core::array::from_fn(|index| match index {
            0..200 => b'a' + index as u8 % 26,
            _ => index as u8,
        });
        for (kind, (name, size, hash)) in [
            ("error_prefetch", 905, 0x4713_73AA),
            ("error_data", 901, 0x9070_A607),
            ("error_undefined", 865, 0x4CA6_CE02),
            ("error_vfp", 922, 0x60F6_603B),
            ("error_exception", 851, 0x411B_044D),
        ]
        .into_iter()
        .enumerate()
        {
            let mut words = error(3, 0);
            words[9] = kind as u32;
            assert_report(name, &words, &text, size, hash);
        }
    }

    #[test]
    fn finds_what_is_broken_like_the_original() {
        let mut hash = Hash::default();
        for code in 0..0x4_0000 {
            let kind = 0x0200_0100 | (code % 0x400 % 7);
            let words = error(kind, 0xFFFC_0000 | code);
            let error = FatalError::new(&words);
            hash.add(error.kind);
            hash.add(error.code.0 as u32);
        }
        assert_eq!(hash, Hash(0x91BD_ABC8));
    }

    #[test]
    fn answers_requests() {
        let mut display = ErrorDisplay {
            user_text: [1; TEXT_SIZE],
            ..ErrorDisplay::new()
        };
        let mut request = |request: [u32; 3], text: &[u8]| {
            let (mut words, mut received) = ([0; 64], [b'x'; TEXT_SIZE]);
            words[..3].copy_from_slice(&request);
            received[..text.len()].copy_from_slice(text);
            display.request(Message {
                service: 0,
                words: &mut words,
                received: &mut received,
            });
            (words[..2].try_into().unwrap(), display.user_text)
        };
        let unchanged = [1; TEXT_SIZE];
        for command in [
            [0x2_0002, 0, 2],
            [0x2_0042, 0x100, 0xA],
            [0x2_0042, 0, 0x402],
        ] {
            assert_eq!(request(command, b"a"), ([0x40, 0xD900_1830], unchanged));
        }
        for command in [0x3_0042, 0] {
            let reply = ([0x40, 0xD900_182F], unchanged);
            assert_eq!(request([command, 0, 0], b"a"), reply);
        }
        let mut text = [0; TEXT_SIZE];
        text[..3].copy_from_slice(b"abc");
        let reply = ([0x2_0040, 0], text);
        assert_eq!(request([0x2_0042, 3, 3 << 14 | 2], b"abc"), reply);
        let reply = ([0x2_0040, 0], [b'x'; TEXT_SIZE]);
        assert_eq!(request([0x2_0042, 0x100, 0x100 << 14 | 2], b""), reply);
    }
}
