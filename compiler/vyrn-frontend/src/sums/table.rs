// Written by sums::tests::the_sum_table_is_fresh from std/option.vyrn and
// std/result.vyrn. Do not edit: the test fails when this file differs from a
// fresh run, and VYRN_PIN=write rewrites it.

use super::Sum;

#[rustfmt::skip]
pub static SUMS: [Sum; 2] = [
    Sum { home: "std/option", name: "Option", params: &["T"], variants: [("None", &[]), ("Some", &[0])] },
    Sum { home: "std/result", name: "Result", params: &["T", "E"], variants: [("Err", &[1]), ("Ok", &[0])] },
];
