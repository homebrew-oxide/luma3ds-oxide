// SPDX-License-Identifier: MIT OR GPL-2.0-or-later
// Copyright (C) 2016-2020 Aurora Wright, TuxSH
//! Descriptions that the client loads in parts: the registers and lists about the system.

use core::fmt::{self, Write};

use crate::Errno;
use crate::context::{Context, Session};
use crate::packet::{Closed, Reply, send_part};
use crate::platform::{MemoryUsage, Platform, Version};
use crate::request::Request;
use crate::text::{Text, until_zero};
use crate::threads::to_client;

/// Describes the registers.
#[doc(alias = "target_xml")]
static TARGET: &[u8] = include_bytes!("xml/target.xml");
/// Describes the other lists.
#[doc(alias = "osdata_xml")]
static LISTS: &[u8] = include_bytes!("xml/osdata.xml");

/// Most processes that a list has.
const PROCESSES: usize = 0x40;

impl<P: Platform> Session<'_, P> {
    /// `qXfer` asks for a part of a description, or wants to write one.
    #[doc(alias = "GDB_HandleQueryXfer")]
    pub fn query_transfer(&mut self, request: Request<'_>) -> Reply {
        let is_colon = |byte| byte == b':';
        let (object, rest) = request.split(is_colon);
        let (operation, rest) = rest.ok_or(Closed)?.split(is_colon);
        let (annex, rest) = rest.ok_or(Closed)?.split(is_colon);
        let rest = rest.ok_or(Closed)?;

        let part = match operation {
            b"read" => match rest.hex(0) {
                Some(([offset, length], _)) => (offset as usize, length as usize),
                None => return self.reply_error(Errno::Malformed),
            },
            b"write" => {
                let is_valid = rest.hex::<1>(b':').is_some_and(|(_, rest)| {
                    let digits = rest.skip(1).text().len();
                    rest.at(0) == b':' && digits != 0 && digits.is_multiple_of(2)
                });
                // Nothing can be written.
                return if is_valid {
                    self.reply_empty()
                } else {
                    self.reply_error(Errno::Malformed)
                };
            }
            _ => return self.reply_error(Errno::Malformed),
        };
        match (object, annex) {
            (b"features", b"target.xml") => self.reply_part(TARGET, part),
            (b"osdata", b"") => self.reply_part(LISTS, part),
            (b"osdata", b"cfwversion") => {
                let mut text = Text::<512>::new();
                write_version(&mut text, self.platform.version())?;
                self.reply_part(text.as_bytes(), part)
            }
            (b"osdata", b"memory") => self.send_memory_list(part),
            (b"osdata", b"processes") => self.send_process_list(part),
            _ => self.reply_empty(),
        }
    }

    fn reply_part(&mut self, data: &[u8], part: (usize, usize)) -> Reply {
        let Context { socket, packet, .. } = &mut *self.context;
        send_part(self.platform, *socket, packet, data, part, false)
    }

    /// The list is made for the first part and stays the same up to the last one.
    #[doc(alias = "GDB_HandleXferOsDataMemory")]
    fn send_memory_list(&mut self, part: (usize, usize)) -> Reply {
        let context = &mut *self.context;
        let list = &mut context.memory_list;
        if list.is_empty() {
            write_memory(list, self.platform.memory_usage())?;
        }
        let (packet, data) = (&mut context.packet, list.as_bytes());
        let reply = send_part(self.platform, context.socket, packet, data, part, false);
        if part.0.saturating_add(part.1) >= list.len() {
            list.clear();
        }
        reply
    }

    #[doc(alias = "GDB_HandleXferOsDataProcesses")]
    fn send_process_list(&mut self, part: (usize, usize)) -> Reply {
        let context = &mut *self.context;
        let list = &mut context.process_list;
        if list.is_empty() {
            write_processes(list, self.platform)?;
        }
        let (packet, data) = (&mut context.packet, list.as_bytes());
        let reply = send_part(self.platform, context.socket, packet, data, part, false);
        if part.0.saturating_add(part.1) >= list.len() {
            list.clear();
        }
        reply
    }
}

#[doc(alias = "GDB_HandleXferOsDataCfwVersion")]
fn write_version(out: &mut impl Write, version: Version) -> fmt::Result {
    out.write_str(concat!(
        "<?xml version=\"1.0\"?>\n<!DOCTYPE target SYSTEM \"osdata.dtd\">\n",
        "<osdata type=\"cfwversion\">\n  <item>\n    <column name=\"Version\">",
    ))?;
    write!(out, "v{}.{}", version.major, version.minor)?;
    if version.build != 0 {
        write!(out, ".{}", version.build)?;
    }
    write!(
        out,
        "</column>\n    <column name=\"Commit hash\">{:08x}</column>\n    \
         <column name=\"Release\">{}</column>\n  </item>\n</osdata>\n",
        version.commit,
        if version.is_release { "Yes" } else { "No" }
    )
}

fn write_memory(out: &mut impl Write, regions: [MemoryUsage; 3]) -> fmt::Result {
    out.write_str(concat!(
        "<?xml version=\"1.0\"?>\n<!DOCTYPE target SYSTEM \"osdata.dtd\">\n",
        "<osdata type=\"memory\">\n",
    ))?;
    for (name, MemoryUsage { used, size }) in ["APPLICATION", "SYSTEM", "BASE"].iter().zip(regions)
    {
        let per_mille = (1000 * u64::from(used)).checked_div(size.into());
        let percent = (5 + per_mille.unwrap_or(0)) / 10;
        let free = size.wrapping_sub(used);
        write!(
            out,
            "  <item>\n    <column name=\"Region\">{name}</column>\n    \
             <column name=\"Bytes used\">{used}</column>\n    \
             <column name=\"Bytes free\">{free}</column>\n    \
             <column name=\"Total size\">{size}</column>\n    \
             <column name=\"Percentage used\">{percent}%</column>\n  </item>\n"
        )?;
    }
    out.write_str("</osdata>\n")
}

fn write_processes<const SIZE: usize, P: Platform>(
    out: &mut Text<SIZE>,
    platform: &P,
) -> fmt::Result {
    // Without a header, because IDA does not accept one.
    out.write_str("<osdata type=\"processes\">")?;
    let mut ids = [0; PROCESSES];
    let count = platform.processes(&mut ids).min(PROCESSES);
    for &id in &ids[..count] {
        let Ok(process) = platform.open_process(id) else {
            continue;
        };
        let name = platform.process_name(&process);
        // As many processes as there can be always fit.
        out.push_whole(|out| {
            let id = to_client(id);
            write!(
                out,
                "<item><column name=\"pid\">{id}</column><column name=\"command\">"
            )?;
            out.push(until_zero(&name))?;
            out.write_str("</column></item>")
        })?;
    }
    out.write_str("</osdata>")
}
