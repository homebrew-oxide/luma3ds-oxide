// SPDX-License-Identifier: MIT OR GPL-2.0-or-later
// Copyright (C) 2016-2020 Aurora Wright, TuxSH
//! Descriptions that the client loads in parts: the registers and lists about the system.

use crate::Errno;
use crate::context::Session;
use crate::packet::{Packet, Reply};
use crate::platform::{MemoryUsage, Platform, Version};
use crate::query::find;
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

const PROCESSES_START: &[u8] = b"<osdata type=\"processes\">";
const PROCESSES_END: &[u8] = b"</osdata>";
/// Size of a process with the longest number and name.
const PROCESS_SIZE: usize = 91;

/// Enough for the longest lists. The original has more, but never uses it.
pub(crate) const MEMORY_LIST_SIZE: usize = 0x480;
pub(crate) const PROCESS_LIST_SIZE: usize =
    PROCESSES_START.len() + PROCESSES * PROCESS_SIZE + PROCESSES_END.len();

/// Sends the part of a description that starts at an offset and has a length.
type Transfer<'s, P> = fn(&mut Session<'s, P>, (usize, usize)) -> Reply;

impl<'s, P: Platform> Session<'s, P> {
    /// What can be read, by object and annex.
    const TRANSFERS: [(&'static str, Transfer<'s, P>); 5] = [
        ("features:read:target.xml", |session, part| {
            session.reply_part(TARGET, part)
        }),
        ("osdata:read:", |session, part| {
            session.reply_part(LISTS, part)
        }),
        ("osdata:read:cfwversion", Self::reply_version),
        ("osdata:read:memory", Self::reply_memory),
        ("osdata:read:processes", Self::reply_processes),
    ];

    /// `qXfer` asks for a part of a description, or wants to write one.
    #[doc(alias = "GDB_HandleQueryXfer")]
    pub fn query_transfer(&mut self, request: Request<'_>) -> Reply {
        let (object, rest) = request.split(b":");
        let (operation, rest) = rest.ok_or(Errno::Closed)?.split(b":");
        let (annex, rest) = rest.ok_or(Errno::Closed)?.split(b":");
        let rest = rest.ok_or(Errno::Closed)?;

        match operation {
            b"read" => {
                let ([offset, length], _) = rest.hex(b",\0")?;
                let name = &request.text()[..object.len() + b":read:".len() + annex.len()];
                match find(&Self::TRANSFERS, name) {
                    Some(transfer) => transfer(self, (offset as usize, length as usize)),
                    None => self.reply_empty(),
                }
            }
            b"write" => {
                let ([_offset], rest) = rest.hex(b":")?;
                let digits = rest.skip(1).text().len();
                if rest.at(0) != b':' || digits == 0 || !digits.is_multiple_of(2) {
                    return Err(Errno::Malformed);
                }
                // Nothing can be written.
                self.reply_empty()
            }
            _ => Err(Errno::Malformed),
        }
    }

    fn reply_part(&mut self, data: &[u8], part: (usize, usize)) -> Reply {
        self.packet.set_part(data, part, false);
        self.send_packet()
    }

    fn reply_version(&mut self, part: (usize, usize)) -> Reply {
        let mut text = Text::<[u8; 512]>::new();
        write_version(&mut text, self.platform.version());
        self.reply_part(text.as_bytes(), part)
    }

    fn reply_memory(&mut self, part: (usize, usize)) -> Reply {
        let context = &mut *self.context;
        let list = &mut context.memory_list;
        if list.is_empty() {
            write_memory(list, self.platform.memory_usage());
        }
        set_list_part(&mut context.packet, list, part);
        self.send_packet()
    }

    fn reply_processes(&mut self, part: (usize, usize)) -> Reply {
        let context = &mut *self.context;
        let list = &mut context.process_list;
        if list.is_empty() {
            write_processes(list, self.platform);
        }
        set_list_part(&mut context.packet, list, part);
        self.send_packet()
    }
}

/// A list is made for its first part and stays the same up to the last one.
#[doc(alias("GDB_HandleXferOsDataMemory", "GDB_HandleXferOsDataProcesses"))]
fn set_list_part(packet: &mut Packet, list: &mut Text, part: (usize, usize)) {
    let data = list.as_bytes();
    let is_last = part.0.saturating_add(part.1) >= data.len();
    packet.set_part(data, part, false);
    if is_last {
        list.clear();
    }
}

#[doc(alias = "GDB_HandleXferOsDataCfwVersion")]
fn write_version(out: &mut Text, version: Version) {
    out.push(
        concat!(
            "<?xml version=\"1.0\"?>\n<!DOCTYPE target SYSTEM \"osdata.dtd\">\n",
            "<osdata type=\"cfwversion\">\n  <item>\n    <column name=\"Version\">",
        )
        .as_bytes(),
    );
    out.format(format_args!("v{}.{}", version.major, version.minor));
    if version.build != 0 {
        out.format(format_args!(".{}", version.build));
    }
    out.format(format_args!(
        "</column>\n    <column name=\"Commit hash\">{:08x}</column>\n    \
         <column name=\"Release\">{}</column>\n  </item>\n</osdata>\n",
        version.commit,
        if version.is_release { "Yes" } else { "No" }
    ));
}

fn write_memory(out: &mut Text, regions: [MemoryUsage; 3]) {
    out.push(
        concat!(
            "<?xml version=\"1.0\"?>\n<!DOCTYPE target SYSTEM \"osdata.dtd\">\n",
            "<osdata type=\"memory\">\n",
        )
        .as_bytes(),
    );
    for (name, MemoryUsage { used, size }) in ["APPLICATION", "SYSTEM", "BASE"].iter().zip(regions)
    {
        let per_mille = (1000 * u64::from(used)).checked_div(size.into());
        let percent = (5 + per_mille.unwrap_or(0)) / 10;
        let free = size.wrapping_sub(used);
        out.format(format_args!(
            "  <item>\n    <column name=\"Region\">{name}</column>\n    \
             <column name=\"Bytes used\">{used}</column>\n    \
             <column name=\"Bytes free\">{free}</column>\n    \
             <column name=\"Total size\">{size}</column>\n    \
             <column name=\"Percentage used\">{percent}%</column>\n  </item>\n"
        ));
    }
    out.push(b"</osdata>\n");
}

fn write_processes<P: Platform>(out: &mut Text, platform: &P) {
    // Without a header, because IDA does not accept one.
    out.push(PROCESSES_START);
    let mut ids = [0; PROCESSES];
    let count = platform.processes(&mut ids).min(PROCESSES);
    for &id in &ids[..count] {
        let Ok(process) = platform.open_process(id) else {
            continue;
        };
        push_process(out, to_client(id), &platform.process_name(&process));
    }
    out.push(PROCESSES_END);
}

fn push_process(out: &mut Text, id: u32, name: &[u8; 8]) {
    out.format(format_args!(
        "<item><column name=\"pid\">{id}</column><column name=\"command\">"
    ));
    out.push(until_zero(name));
    out.push(b"</column></item>");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn longest_lists_fit() {
        let mut list = Text::<[u8; MEMORY_LIST_SIZE]>::new();
        for (used, size) in [(u32::MAX, u32::MAX), (u32::MAX, 1), (1 << 31, u32::MAX)] {
            list.clear();
            write_memory(&mut list, [MemoryUsage { used, size }; 3]);
            assert!(list.as_bytes().ends_with(b"</item>\n</osdata>\n"));
        }

        let mut list = Text::<[u8; PROCESS_LIST_SIZE]>::new();
        list.push(PROCESSES_START);
        for _ in 0..PROCESSES {
            push_process(&mut list, u32::MAX, b"12345678");
        }
        list.push(PROCESSES_END);
        assert_eq!(list.as_bytes().len(), PROCESS_LIST_SIZE);
    }
}
