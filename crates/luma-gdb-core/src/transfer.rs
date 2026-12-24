// SPDX-License-Identifier: MIT OR GPL-2.0-or-later
// Copyright (C) 2016-2020 Aurora Wright, TuxSH
//! Descriptions that the client loads in parts: the registers and lists about the system.

use crate::Errno;
use crate::context::Session;
use crate::packet::{Part, Reply};
use crate::platform::{MemoryUsage, Platform, Version};
use crate::query::find;
use crate::request::Request;
use crate::text::until_zero;
use crate::threads::to_client;

/// Describes the registers.
#[doc(alias = "target_xml")]
static TARGET: &[u8] = include_bytes!("xml/target.xml");
/// Describes the other lists.
#[doc(alias = "osdata_xml")]
static LISTS: &[u8] = include_bytes!("xml/osdata.xml");

/// Most processes that a list has.
const PROCESSES: usize = 0x40;

/// What the lists show. The client reads them in parts, and they stay the same up to the last one.
pub(crate) struct Lists {
    #[doc(alias = "memoryOsInfoXmlData")]
    memory: Option<[MemoryUsage; 3]>,
    process_count: Option<usize>,
    #[doc(alias = "processesOsInfoXmlData")]
    processes: [Process; PROCESSES],
}

#[derive(Clone, Copy)]
struct Process {
    id: u32,
    name: [u8; 8],
}

/// Writes a description, of which only one part is sent.
type Description<P> = fn(&mut Lists, &P, &mut Part<'_>);

impl<P: Platform> Session<'_, P> {
    /// What can be read, by object and annex.
    const DESCRIPTIONS: [(&'static str, Description<P>); 5] = [
        ("features:read:target.xml", |_, _, out| out.push(TARGET)),
        ("osdata:read:", |_, _, out| out.push(LISTS)),
        ("osdata:read:cfwversion", |_, platform, out| {
            write_version(out, platform.version());
        }),
        ("osdata:read:memory", Lists::write_memory),
        ("osdata:read:processes", Lists::write_processes),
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
                let Some(write) = find(&Self::DESCRIPTIONS, name) else {
                    return self.reply_empty();
                };
                let context = &mut *self.context;
                let mut part = context.packet.start_part(offset, length);
                write(&mut context.lists, self.platform, &mut part);
                part.finish();
                self.send_packet()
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
}

impl Lists {
    pub const fn new() -> Self {
        Self {
            memory: None,
            process_count: None,
            processes: [Process {
                id: 0,
                name: [0; 8],
            }; PROCESSES],
        }
    }

    pub fn clear(&mut self) {
        self.memory = None;
        self.process_count = None;
    }

    #[doc(alias = "GDB_HandleXferOsDataMemory")]
    fn write_memory<P: Platform>(&mut self, platform: &P, out: &mut Part<'_>) {
        let regions = self.memory.get_or_insert_with(|| platform.memory_usage());
        out.push(
            concat!(
                "<?xml version=\"1.0\"?>\n<!DOCTYPE target SYSTEM \"osdata.dtd\">\n",
                "<osdata type=\"memory\">\n",
            )
            .as_bytes(),
        );
        for (name, &mut MemoryUsage { used, size }) in
            ["APPLICATION", "SYSTEM", "BASE"].iter().zip(regions)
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
        if out.is_last() {
            self.memory = None;
        }
    }

    #[doc(alias = "GDB_HandleXferOsDataProcesses")]
    fn write_processes<P: Platform>(&mut self, platform: &P, out: &mut Part<'_>) {
        let count = match self.process_count {
            Some(count) => count,
            None => self.list_processes(platform),
        };
        // Without a header, because IDA does not accept one.
        out.push(b"<osdata type=\"processes\">");
        for process in &self.processes[..count] {
            out.format(format_args!(
                "<item><column name=\"pid\">{}</column><column name=\"command\">",
                process.id
            ));
            out.push(until_zero(&process.name));
            out.push(b"</column></item>");
        }
        out.push(b"</osdata>");
        if out.is_last() {
            self.process_count = None;
        }
    }

    fn list_processes<P: Platform>(&mut self, platform: &P) -> usize {
        let mut ids = [0; PROCESSES];
        let listed = platform.processes(&mut ids).min(PROCESSES);
        let mut count = 0;
        for &id in &ids[..listed] {
            let Ok(process) = platform.open_process(id) else {
                continue;
            };
            self.processes[count] = Process {
                id: to_client(id),
                name: platform.process_name(&process),
            };
            count += 1;
        }
        self.process_count = Some(count);
        count
    }
}

#[doc(alias = "GDB_HandleXferOsDataCfwVersion")]
fn write_version(out: &mut Part<'_>, version: Version) {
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
