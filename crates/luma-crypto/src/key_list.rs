// SPDX-License-Identifier: GPL-3.0-or-later
// `build.rs` reads this list as well.
keys! {
    /// Key 1 of the secret sector, for the first two versions of the ARM9 loader.
    #[doc(alias = "key1s")]
    secret_key_1_retail: 16,
    #[doc(alias = "key1s")]
    secret_key_1_dev: 16,
    /// Key 2 of the secret sector, for the last version of the ARM9 loader.
    #[doc(alias = "key2s")]
    secret_key_2_retail: 16,
    #[doc(alias = "key2s")]
    secret_key_2_dev: 16,
    /// Key Y of slot 0x3D for the tickets of system titles.
    #[doc(alias = "keyY0x3D")]
    common_key_y_1: 16,
    /// Key Y of slot 0x05, for the CTRNAND of the New 3DS.
    #[doc(alias = "keyY0x5")]
    key_y_0x05: 16,
    #[doc(alias = "keyY0x24")]
    key_y_0x24: 16,
    #[doc(alias = "keyX0x25s")]
    key_x_0x25_retail: 16,
    #[doc(alias = "keyX0x25s")]
    key_x_0x25_dev: 16,
    #[doc(alias = "keyY0x2Fs")]
    key_y_0x2f_retail: 16,
    #[doc(alias = "keyY0x2Fs")]
    key_y_0x2f_dev: 16,
    /// Decrypted with key 1 of the secret sector, this is the key X of slot 0x18.
    #[doc(alias = "keyBlocks")]
    key_x_0x18_source: 16,
    /// Decrypted with key 2 of the secret sector, this is the key X of slot 0x19. The next six
    /// slots have the same with a higher last byte.
    #[doc(alias = "keyBlocks")]
    key_x_0x19_source: 16,
    /// Key Y of DSi slot 2.
    #[doc(alias = "key2YDev")]
    twl_key_y_2_dev: 16,
    /// Key Y of DSi slot 3.
    #[doc(alias = "key3YDev")]
    twl_key_y_3_dev: 16,
    /// The two words in the middle of key X of DSi slot 3.
    #[doc(alias = "k3X")]
    twl_key_x_3_dev: 8,
    /// Last word of key Y of DSi slot 3. The boot ROM leaves the first three.
    #[doc(alias = "last3YWord")]
    twl_key_y_3_retail_end: 4,
    /// Difference between the console ID of the boot ROM and that for DSi titles.
    #[doc(alias = "twlConsoleId")]
    twl_console_id_mask: 8,
}
