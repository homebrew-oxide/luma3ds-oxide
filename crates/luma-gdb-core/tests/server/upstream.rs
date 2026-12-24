// SPDX-License-Identifier: MIT OR GPL-2.0-or-later
//! The expected traces come from the original C code, run against the same simulated console. Bugs
//! that end or block the original had to be corrected there first.

use crate::sim::{Host, session};

#[test]
fn answers_like_the_original() {
    let expected: [(u64, u64); 16] = [
        (0, 0x5fe8_625a_d4b9_3e31),
        (1, 0x436a_8e97_5cac_bf80),
        (2, 0xd704_d55d_e11c_f6e3),
        (3, 0xc25a_9c7c_bdbe_5caf),
        (4, 0xf1e3_f76f_8c58_c387),
        (5, 0x4f20_9b8f_8e2d_293a),
        (6, 0xfb1f_851b_e5e5_8ccf),
        (7, 0x31af_797f_9d51_15a0),
        (8, 0xb73e_d0a1_4b82_beb8),
        (9, 0xbbf6_799a_d435_5b05),
        (10, 0xb979_31a8_d434_6452),
        (11, 0xa870_d600_4c4f_ac32),
        (12, 0xba78_c666_adb8_3427),
        (13, 0xe3cd_4359_d527_a6ae),
        (14, 0x1cb4_c9d7_6be1_95b0),
        (15, 0x68b8_9f8e_b155_bf8b),
    ];
    for (seed, expected) in expected {
        let console = session::console();
        let host = Host::start(&console);
        let trace = session::run(seed, &console, &host);
        host.stop();
        assert_eq!(session::hash(&trace), expected, "seed {seed}");
    }
}
