// Written by prelude::tests::the_limits_are_fresh from the std homes.
// Do not edit: the test fails when this file differs from a fresh run, and
// VYRN_PIN=write rewrites it.

/// Each `intrinsic type` whose declaration states a `where` on its parameters, by
/// name, as the declaration a program would write.
#[rustfmt::skip]
pub const LIMITS: &[(&str, &str)] = &[
    ("Int", "type Int<N: UInt32> = Int64 where N == 8 || N == 16 || N == 32 || N == 64"),
    ("Simd", "type Simd<T, N: UInt32> = Int64 where sizeOf<T>() * N == 16 || sizeOf<T>() * N == 32 || sizeOf<T>() * N == 64"),
    ("SimdMask", "type SimdMask<N: UInt32> = Int64 where N == 2 || N == 4 || N == 8 || N == 16 || N == 32 || N == 64"),
    ("UInt", "type UInt<N: UInt32> = Int64 where N == 8 || N == 16 || N == 32 || N == 64"),
];
