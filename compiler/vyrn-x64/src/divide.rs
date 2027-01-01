//! Division by a constant as a multiplication or a shift, after Granlund and
//! Montgomery, "Division by invariant integers using multiplication".

/// How `n / d` comes from a product, for 64-bit `n`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Magic {
    /// The factor, or its low 64 bits if `carries`.
    pub by: u64,
    /// Whether the factor is `by` and 2^64 more.
    pub carries: bool,
    /// How far the high half of the product shifts to the right.
    pub shift: u8,
}

/// The factor for whole numbers below 2^`bits` and the divisor `d`, which is no power
/// of 2. `factor * n / 2^(64 + shift)`, rounded down, is `n / d` if the factor passes
/// `2^(64 + shift) / d` by no more than `2^(64 + shift - bits) / d`.
fn magic(d: u64, bits: u32) -> Magic {
    let d = u128::from(d);
    for shift in 0..64u32 {
        // Below 2^128, and `d` does not divide it.
        let whole = 1u128 << (64 + shift);
        let factor = whole / d + 1;
        if factor * d - whole <= 1u128 << (64 + shift - bits) {
            return Magic {
                by: factor as u64,
                carries: factor >> 64 != 0,
                shift: shift as u8,
            };
        }
    }
    unreachable!("a shift below 64 serves every divisor")
}

/// For whole numbers without a sign, and a divisor below 2^63.
pub fn unsigned(d: u64) -> Magic {
    magic(d, 64)
}

/// For whole numbers with a sign, `d` being the size of the divisor. The product rounds
/// down, so a negative number then needs 1 more.
pub fn signed(d: u64) -> Magic {
    magic(d, 63)
}

/// For whole numbers of 32 bits, held in 64: no shift, and never a carry.
pub fn half(d: u32) -> u64 {
    u64::MAX / u64::from(d) + 1
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Numbers around the edges of `d`'s multiples and of the range, and some between.
    fn numbers(d: u64) -> impl Iterator<Item = u64> {
        let ends = [
            0,
            1,
            d,
            i64::MAX as u64,
            1 << 63,
            u64::MAX,
            u64::MAX / d * d,
        ];
        let near = ends
            .into_iter()
            .flat_map(|e| (0..4).flat_map(move |k| [e.wrapping_add(k), e.wrapping_sub(k)]));
        let mut x = d;
        near.chain((0..200).map(move |_| {
            x = x.wrapping_mul(0x5851_F42D_4C95_7F2D).wrapping_add(1);
            x >> (x & 63)
        }))
    }

    fn divisors() -> impl Iterator<Item = u64> {
        let mut x = 7u64;
        let some = (0..3000).map(move |_| {
            x = x.wrapping_mul(0x5851_F42D_4C95_7F2D).wrapping_add(1);
            (x >> (x & 63)).max(3)
        });
        let ends = (1..64).flat_map(|k| [(1u64 << k) - 1, (1 << k) + 1]);
        (3..3000)
            .chain(some)
            .chain(ends)
            .chain([1_000_000_007])
            .filter(|d| (3..1 << 63).contains(d) && !d.is_power_of_two())
    }

    #[test]
    fn a_product_gives_the_quotient() {
        for d in divisors() {
            let (u, s) = (unsigned(d), signed(d));
            assert!(!s.carries, "{d}");
            for n in numbers(d) {
                // The whole product has a 129th bit, so its parts add up after.
                let high = (u128::from(u.by) * u128::from(n)) >> 64;
                let sum = high + if u.carries { u128::from(n) } else { 0 };
                assert_eq!((sum >> u.shift) as u64, n / d, "{n} / {d}");
                let n = n as i64;
                let high = ((i128::from(s.by) * i128::from(n)) >> 64) >> s.shift;
                let q = high as i64 + i64::from(n < 0);
                assert_eq!(q, n / d as i64, "{n} / {d}");
            }
            if let Ok(d) = u32::try_from(d) {
                for n in numbers(u64::from(d)) {
                    let high = |n: i128| ((i128::from(half(d)) * n) >> 64) as i64;
                    assert_eq!(high(i128::from(n as u32)), i64::from(n as u32 / d));
                    let q = high(i128::from(n as i32)) + i64::from((n as i32) < 0);
                    assert_eq!(q, i64::from(n as i32) / i64::from(d));
                }
            }
        }
    }
}
