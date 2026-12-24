// SPDX-License-Identifier: MIT
// Copyright (c) 2016 Yifan Lu
// Copyright (c) 2016-2020 AuroraWright, TuxSH
//! The plugin loader in Rosalina.

use ctru_ipc::Header;
use ctru_sys::{RawHandle, Result, svc, tls};
use luma_module::{require, wait_for_port};

/// Has a plugin load into a process that did not start yet. `reboots` tells that the console
/// restarts first, so this asks whether plugins are on at all.
#[doc(alias = "PLGLDR_LoadPlugin")]
pub fn load_plugin(process: RawHandle, is_homebrew: bool, reboots: bool) {
    const LOAD_PLUGIN: Header = Header::new(1, 2, 0);

    let id = require(svc::process_id(process));
    let port = wait_for_port(|| svc::connect_to_port(c"plg:ldr"));
    if !reboots || is_enabled(port.raw()) {
        // What the plugin loader answers does not matter.
        require(request(port.raw(), [LOAD_PLUGIN.0, id, is_homebrew.into()]));
    }
}

#[doc(alias = "PLGLDR__IsPluginLoaderEnabled")]
fn is_enabled(port: RawHandle) -> bool {
    const IS_ENABLED: Header = Header::new(2, 0, 0);
    request(port, [IS_ENABLED.0, 0, 0]).is_ok_and(|[_, _, enabled]| enabled != 0)
}

/// Sends a request without buffers and returns the first words of the reply.
fn request(port: RawHandle, words: [u32; 3]) -> Result<[u32; 3]> {
    let buffer = tls::command_buffer().cast();
    // SAFETY: the buffer belongs to this thread, nothing borrows it, and the request does not
    // describe any memory.
    unsafe {
        buffer.write(words);
        svc::send_sync_request(port)?;
        Ok(buffer.read())
    }
}
