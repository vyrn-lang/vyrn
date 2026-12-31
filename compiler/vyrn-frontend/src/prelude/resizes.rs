// Written by prelude::tests::the_method_resizes_are_fresh from the std homes
// and the protocol members of prelude.vyrn. Do not edit: the test fails when
// this file differs from a fresh run, and VYRN_PIN=write rewrites it.

#[rustfmt::skip]
pub static RESIZES: &[(&str, &[super::Resize], &[super::Flow])] = &[
    ("@reserve", &[((None, None), (0, Some(0)))], &[super::Flow::Copy { from: 0 }]),
    ("@clear", &[], &[super::Flow::Empty]),
    ("@copyFrom", &[], &[super::Flow::Copy { from: 1 }]),
    ("@append", &[], &[super::Flow::Append { from: 0, rest: 1 }]),
    ("@push", &[((None, None), (1, Some(1)))], &[super::Flow::Extend { from: 0, elem: 1 }]),
    ("@pop", &[((None, None), (-1, Some(-1))), ((Some(0), Some(0)), (0, Some(0)))], &[super::Flow::Truncate { arr: 0 }]),
    ("@swapRemove", &[((None, None), (-1, Some(-1)))], &[super::Flow::SwapOut { arr: 0, at: 1 }]),
    ("@replace", &[((None, None), (0, Some(0)))], &[super::Flow::Write { arr: 0, at: 1, elem: 2 }]),
    ("@copy", &[], &[super::Flow::Same { from: 0 }]),
    ("bytes", &[((None, None), (0, Some(0)))], &[]),
];

#[rustfmt::skip]
pub static ITEMS: &[(&str, usize, &[&str])] = &[
    ("@keys", 0, &["LawfulHash"]),
];
