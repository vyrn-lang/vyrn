//! The search behind `omega`: Fourier-Motzkin elimination over the
//! rationals, from rows the caller tightens over the integers first
//! ([`tighten`]). Each derived row keeps the multipliers of the given rows that
//! sum to it, so a refutation is a certificate the logic kernel checks
//! (std/logic/arithmetic's `Cert`), and nothing here is trusted.

/// `c + sum ts[i] * x_i >= 0`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub ts: Vec<i128>,
    pub c: i128,
}

/// Rows the elimination may hold at once before it gives up.
const LIMIT: usize = 4096;

/// A derived row and the multipliers of the given rows whose sum it is.
struct Derived {
    ts: Vec<i128>,
    c: i128,
    why: Vec<i128>,
}

/// Nonnegative multipliers, one per row of `rows`, whose weighted sum has
/// every coefficient zero and a negative constant: no point satisfies every
/// row. `None` where no such sum exists over the rationals, or where the
/// elimination passes [`LIMIT`] rows or overflows. It removes the variables
/// in index order.
pub fn refute(rows: &[Row]) -> Option<Vec<i128>> {
    eliminate(rows, false)
}

/// [`refute`], removing first, at each turn, the variable whose removal
/// derives the fewest rows. The integer prover keeps [`refute`]'s order, so
/// its certificates do not move; a product of premises needs this one, or
/// the rows pass [`LIMIT`].
pub fn refute_fewest(rows: &[Row]) -> Option<Vec<i128>> {
    eliminate(rows, true)
}

fn eliminate(rows: &[Row], fewest: bool) -> Option<Vec<i128>> {
    let n = rows.iter().map(|r| r.ts.len()).max().unwrap_or(0);
    let mut live: Vec<Derived> = (rows.iter().enumerate())
        .map(|(i, r)| {
            let mut ts = r.ts.clone();
            ts.resize(n, 0);
            let mut why = vec![0; rows.len()];
            why[i] = 1;
            Derived { ts, c: r.c, why }
        })
        .collect();
    let mut left: Vec<usize> = (0..n).collect();
    // Each turn removes the variable `x` from every row.
    while !left.is_empty() {
        let derived = |x: usize| {
            let count = |sign: i128| live.iter().filter(|r| r.ts[x].signum() == sign).count();
            count(1) * count(-1)
        };
        let at = match fewest {
            true => (0..left.len()).min_by_key(|&k| derived(left[k]))?,
            false => 0,
        };
        let x = left.remove(at);
        if let Some(r) = live
            .iter()
            .find(|r| r.c < 0 && r.ts.iter().all(|k| *k == 0))
        {
            return Some(r.why.clone());
        }
        let (pos, rest): (Vec<Derived>, Vec<Derived>) = live.into_iter().partition(|r| r.ts[x] > 0);
        let (neg, mut next): (Vec<Derived>, Vec<Derived>) =
            rest.into_iter().partition(|r| r.ts[x] < 0);
        for p in &pos {
            for q in &neg {
                next.push(combine(-q.ts[x], p, p.ts[x], q)?);
                if next.len() > LIMIT {
                    return None;
                }
            }
        }
        live = next;
    }
    (live.into_iter())
        .find(|r| r.c < 0 && r.ts.iter().all(|k| *k == 0))
        .map(|r| r.why)
}

/// `r` with its coefficients divided by their greatest common divisor `d`
/// and its constant floored, and `d`, where `d > 1`: std/logic/arithmetic's `Cut`. It
/// holds over the integers wherever `r` does.
pub fn tighten(r: &Row) -> Option<(Row, i128)> {
    let d = r.ts.iter().fold(0, |g, k| gcd(g, k.unsigned_abs()));
    let d = i128::try_from(d).ok().filter(|d| *d > 1)?;
    let cut = Row {
        ts: r.ts.iter().map(|k| k / d).collect(),
        c: r.c.div_euclid(d),
    };
    Some((cut, d))
}

/// `a * p + b * q`, divided by the greatest common divisor of its numbers.
fn combine(a: i128, p: &Derived, b: i128, q: &Derived) -> Option<Derived> {
    let mix = |x: &[i128], y: &[i128]| -> Option<Vec<i128>> {
        (x.iter().zip(y))
            .map(|(u, v)| a.checked_mul(*u)?.checked_add(b.checked_mul(*v)?))
            .collect()
    };
    let ts = mix(&p.ts, &q.ts)?;
    let c = a.checked_mul(p.c)?.checked_add(b.checked_mul(q.c)?)?;
    let why = mix(&p.why, &q.why)?;
    let g = (ts.iter().chain(&why).chain([&c])).fold(0, |g, k| gcd(g, k.unsigned_abs()));
    let g = g.max(1) as i128;
    Some(Derived {
        ts: ts.iter().map(|k| k / g).collect(),
        c: c / g,
        why: why.iter().map(|k| k / g).collect(),
    })
}

fn gcd(a: u128, b: u128) -> u128 {
    match b {
        0 => a,
        _ => gcd(b, a % b),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(ts: &[i128], c: i128) -> Row {
        Row { ts: ts.to_vec(), c }
    }

    /// The multipliers sum the rows to a negative constant.
    fn sums_negative(rows: &[Row], why: &[i128]) -> bool {
        let n = rows.iter().map(|r| r.ts.len()).max().unwrap_or(0);
        let mut ts = vec![0; n];
        let mut c = 0;
        for (r, k) in rows.iter().zip(why) {
            assert!(*k >= 0);
            r.ts.iter().enumerate().for_each(|(i, t)| ts[i] += k * t);
            c += k * r.c;
        }
        c < 0 && ts.iter().all(|t| *t == 0)
    }

    #[test]
    fn no_row_has_no_refutation() {
        assert_eq!(refute(&[]), None);
    }

    #[test]
    fn a_negative_constant_refutes_itself() {
        assert_eq!(refute(&[row(&[], -1)]), Some(vec![1]));
    }

    #[test]
    fn a_cancelled_equation_refutes_its_negation() {
        // x - y >= 0, y - x >= 0, and x - y - 1 >= 0.
        let rows = [row(&[1, -1], 0), row(&[-1, 1], 0), row(&[1, -1], -1)];
        let why = refute(&rows).expect("a refutation");
        assert!(sums_negative(&rows, &why));
    }

    #[test]
    fn a_satisfiable_system_has_none() {
        let rows = [row(&[1, 0], 0), row(&[0, 1], 0), row(&[1, -1], -1)];
        assert_eq!(refute(&rows), None);
    }

    #[test]
    fn tightening_floors_the_constant() {
        assert_eq!(tighten(&row(&[2, -4], -1)), Some((row(&[1, -2], -1), 2)));
        assert_eq!(tighten(&row(&[-2, 2], 1)), Some((row(&[-1, 1], 0), 2)));
        assert_eq!(tighten(&row(&[3, 1], -1)), None);
        assert_eq!(tighten(&row(&[0, 0], -1)), None);
    }

    #[test]
    fn a_chain_of_three_needs_every_link() {
        // x <= y, y <= z, z + 1 <= x.
        let rows = [
            row(&[-1, 1, 0], 0),
            row(&[0, -1, 1], 0),
            row(&[1, 0, -1], -1),
        ];
        let why = refute(&rows).expect("a refutation");
        assert!(sums_negative(&rows, &why));
        assert!(why.iter().all(|k| *k > 0));
    }
}
