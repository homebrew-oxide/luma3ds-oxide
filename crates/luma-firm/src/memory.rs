// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH

use core::ops::Range;

/// Where firmware and payloads wait for their start.
pub const FIRM_ADDRESS: u32 = 0x2000_1000;
/// End of the memory for them. The ARM11 waits behind it.
#[cfg(target_arch = "arm")]
const FIRM_END: u32 = 0x27FF_E000;
pub(crate) const VRAM: Range<u32> = 0x1800_0000..0x1860_0000;
pub(crate) const AXI_WRAM: Range<u32> = 0x1FF0_0000..0x1FF8_0000;
#[cfg(target_arch = "arm")]
const BOOT_ROM_COPY: usize = 0x0808_0000;
#[cfg(target_arch = "arm")]
const DEVICE_ID: usize = 0x01FF_B804;
pub(crate) const BOOT_ROM_SIZE: usize = 0x1_0000;

/// The memory that firmware is loaded to and what others have left in there.
pub struct Memory<'a> {
    /// The memory from [`FIRM_ADDRESS`] on.
    pub firm: &'a mut [u8],
    /// The whole VRAM. Our own FIRM puts the kernel extension and the system modules there.
    pub vram: &'a mut [u8],
    /// The part of the AXI WRAM for system modules.
    pub axi_wram: &'a mut [u8],
    /// Where boot9strap leaves a copy of the ROM of the ARM9.
    pub boot_rom: &'a [u8; BOOT_ROM_SIZE],
    /// Number of the console, which names the folder for backups.
    #[doc(alias = "deviceId")]
    pub device_id: u32,
}

#[cfg(target_arch = "arm")]
impl Memory<'static> {
    /// The memory of the console that runs this code.
    ///
    /// # Safety
    ///
    /// Nothing else may use these places as long as the result or a reference from it is in use:
    /// 0x20001000 to 0x27FFE000, the VRAM, 0x1FF00000 to 0x1FF80000 and 0x08080000 to 0x08090000.
    /// So there may not be two results at once, but a new one after the last is gone. The start of
    /// the ITCM must still be as the boot ROM left it.
    #[allow(unsafe_code)]
    pub unsafe fn of_console() -> Self {
        use core::ptr::{with_exposed_provenance as at, with_exposed_provenance_mut as at_mut};
        use core::slice;

        let region = |range: Range<u32>| {
            let start = at_mut(range.start as usize);
            // SAFETY: called with three ranges that are always readable and writable on the console
            // and do not overlap. The caller promises that they are not in use.
            unsafe { slice::from_raw_parts_mut(start, range.len()) }
        };
        Self {
            firm: region(FIRM_ADDRESS..FIRM_END),
            vram: region(VRAM),
            axi_wram: region(AXI_WRAM),
            // SAFETY: see above.
            boot_rom: unsafe { &*at(BOOT_ROM_COPY) },
            // SAFETY: a readable word that the caller promises not to have changed.
            device_id: unsafe { *at(DEVICE_ID) },
        }
    }
}
