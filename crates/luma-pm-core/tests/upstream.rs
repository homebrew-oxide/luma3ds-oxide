// SPDX-License-Identifier: MIT
//! The expected traces come from the original C code, run in the same simulated world.

mod sim;

#[path = "sim/run.rs"]
mod run;

use sim::{Sim, hash};

/// The traces of 32 runs from `first` on.
fn traces(first: u64) -> String {
    (first..first + 32)
        .map(|seed| {
            let sim = Sim::new(seed);
            // Runs end where the original would break, too.
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run::run(&sim)));
            sim.trace()
        })
        .collect()
}

#[test]
fn behaves_like_the_original() {
    let expected: [u64; 8] = [
        0x55c8_562a_cc7c_3ec2,
        0xb937_607e_b29c_458a,
        0xa1a2_e248_acec_8b1f,
        0x60ce_0f4b_3ef1_618e,
        0x6e46_4f89_3aff_ed6a,
        0xec5e_42e7_6e29_6262,
        0x0c78_43d1_14ff_e74f,
        0xe3d1_4ff3_b05c_cdda,
    ];
    for (block, expected) in (0..).zip(expected) {
        assert_eq!(
            hash(traces(block * 32).as_bytes()),
            expected,
            "block {block}"
        );
    }
}
