// SPDX-License-Identifier: MIT
//! The expected traces come from the original C code, run in the same simulated world.

mod sim;

#[path = "sim/run.rs"]
mod run;

use sim::{Sim, hash};

#[test]
fn behaves_like_the_original() {
    let expected: [(u64, u64); 8] = [
        (0, 0xfe1f_38be_80af_f331),
        (1, 0x5aa3_2ede_a308_f57c),
        (2, 0x969c_9243_db94_742b),
        (3, 0x3991_07be_5220_231f),
        (4, 0x8569_7566_10c1_a863),
        (5, 0x0c24_f2ea_627a_4652),
        (6, 0xcc31_0812_cf2d_df43),
        (7, 0xfe6d_25c5_3dbc_8149),
    ];
    for (seed, expected) in expected {
        let sim = Sim::new(seed);
        // Runs end where the original would break, too.
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run::run(&sim)));
        assert_eq!(hash(&sim.trace()), expected, "seed {seed}");
    }
}

#[test]
fn waiting_client_gets_the_service_of_a_closed_session() {
    assert!(run::reconnect(&Sim::new(0)));
}
