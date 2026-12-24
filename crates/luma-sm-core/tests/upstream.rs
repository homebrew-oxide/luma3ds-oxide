// SPDX-License-Identifier: MIT
//! The expected traces come from the original C code, run against the same simulated kernel.

mod sim;

use luma_sm_core::Sm;
use sim::{STEPS, Sim, hash};

#[test]
fn answers_like_the_original() {
    let expected: [(u64, u64); 8] = [
        (0, 0x9dac_b1bc_aa3f_949c),
        (1, 0xe501_04a4_4e65_cdc5),
        (2, 0xe57b_fac9_5766_8a49),
        (3, 0x54ce_925e_ef1f_34e1),
        (4, 0x1b57_a972_196d_2dd8),
        (5, 0x94a0_be3c_c53f_48ac),
        (6, 0x88cf_7154_07e9_d301),
        (7, 0x522e_eb51_b6a5_28f3),
    ];
    for (seed, expected) in expected {
        let mut kernel = Sim::new(seed);
        let environment = kernel.environment.unwrap();
        // Some runs end because a table is full, in the original as well.
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut sm = Box::new(Sm::new());
            let mut cmdbuf = [0; 64];
            sm.start(&mut kernel, environment);
            for _ in 0..STEPS {
                sm.step(&mut kernel, &mut cmdbuf);
            }
        }));
        assert_eq!(hash(&kernel.trace), expected, "seed {seed}");
    }
}
