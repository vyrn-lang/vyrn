//! A refutation of linear rows over the rationals by the simplex method:
//! nonnegative multipliers whose weighted sum of the rows has every
//! coefficient zero and a negative constant (Farkas' lemma). It answers the
//! same question as [`crate::omega::refute`], and where the rows have no
//! refutation it says so after a handful of pivots, where an elimination
//! may derive thousands of rows first. Nothing here is trusted: the caller
//! checks the sum, and the logic kernel checks the certificate.

use crate::omega::Row;

/// An exact rational `n / d`, `d > 0`, in lowest terms.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Q {
    n: i128,
    d: i128,
}

fn gcd(a: i128, b: i128) -> i128 {
    let (mut a, mut b) = (a.unsigned_abs(), b.unsigned_abs());
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a as i128
}

impl Q {
    const ZERO: Q = Q { n: 0, d: 1 };

    fn int(n: i128) -> Q {
        Q { n, d: 1 }
    }

    fn new(n: i128, d: i128) -> Option<Q> {
        if d == 0 {
            return None;
        }
        let g = gcd(n, d).max(1);
        let (n, d) = (n / g, d / g);
        Some(match d < 0 {
            true => Q {
                n: n.checked_neg()?,
                d: d.checked_neg()?,
            },
            false => Q { n, d },
        })
    }

    fn add(self, o: Q) -> Option<Q> {
        let g = gcd(self.d, o.d);
        let l = (self.d / g).checked_mul(o.d)?;
        let a = self.n.checked_mul(l / self.d)?;
        let b = o.n.checked_mul(l / o.d)?;
        Q::new(a.checked_add(b)?, l)
    }

    fn sub(self, o: Q) -> Option<Q> {
        self.add(Q {
            n: o.n.checked_neg()?,
            d: o.d,
        })
    }

    fn mul(self, o: Q) -> Option<Q> {
        let (g1, g2) = (gcd(self.n, o.d).max(1), gcd(o.n, self.d).max(1));
        let n = (self.n / g1).checked_mul(o.n / g2)?;
        let d = (self.d / g2).checked_mul(o.d / g1)?;
        Q::new(n, d)
    }

    fn div(self, o: Q) -> Option<Q> {
        self.mul(Q::new(o.d, o.n)?)
    }

    fn positive(self) -> bool {
        self.n > 0
    }
}

/// The pivots a search may take before it gives up.
const PIVOTS: usize = 4096;

/// `Some(Some(ks))`: nonnegative integer multipliers, one per row, whose
/// weighted sum of `rows` has every coefficient zero and a negative
/// constant. `Some(None)`: no such multipliers exist, so no elimination
/// finds one. `None` where the arithmetic overflows or the pivots run out.
pub fn refute(rows: &[Row]) -> Option<Option<Vec<i128>>> {
    let m = rows.len();
    let n = rows.iter().map(|r| r.ts.len()).max().unwrap_or(0);
    // The multipliers `l >= 0` with `sum l_i ts_i[j] = 0` for each `j` and
    // `sum l_i (-c_i) = 1`, each equation with an artificial of its own:
    // phase one of the simplex method minimizes the artificials' sum.
    let eqs = n + 1;
    let cols = m + eqs;
    let mut t: Vec<Vec<Q>> = Vec::with_capacity(eqs);
    let mut rhs: Vec<Q> = Vec::with_capacity(eqs);
    for j in 0..eqs {
        let mut row = vec![Q::ZERO; cols];
        for (i, r) in rows.iter().enumerate() {
            row[i] = match j < n {
                true => Q::int(r.ts.get(j).copied().unwrap_or(0)),
                false => Q::int(r.c.checked_neg()?),
            };
        }
        row[m + j] = Q::int(1);
        t.push(row);
        rhs.push(Q::int(i128::from(j == n)));
    }
    let mut basis: Vec<usize> = (m..cols).collect();
    // The objective row: the sum of the equations, whose entries are the
    // reduced costs of maximizing minus the artificials' sum.
    let mut obj = vec![Q::ZERO; cols];
    let mut val = Q::ZERO;
    for (row, b) in t.iter().zip(&rhs) {
        for (o, x) in obj.iter_mut().zip(row) {
            *o = o.add(*x)?;
        }
        val = val.add(*b)?;
    }
    for c in m..cols {
        obj[c] = Q::ZERO;
    }
    for _ in 0..PIVOTS {
        // Bland's rule: the first column that lowers the objective enters,
        // and the first row of the tightest ratio leaves.
        let Some(enter) = (0..cols).find(|&c| obj[c].positive() && !basis.contains(&c)) else {
            if val.n != 0 {
                return Some(None);
            }
            let mut l = vec![Q::ZERO; m];
            for (r, &b) in basis.iter().enumerate() {
                if b < m {
                    l[b] = rhs[r];
                }
            }
            return integers(&l).map(Some);
        };
        let mut leave: Option<(usize, Q)> = None;
        for r in 0..eqs {
            if !t[r][enter].positive() {
                continue;
            }
            let ratio = rhs[r].div(t[r][enter])?;
            let better = match leave {
                None => true,
                Some((s, best)) => {
                    let d = ratio.sub(best)?;
                    d.n < 0 || (d.n == 0 && basis[r] < basis[s])
                }
            };
            if better {
                leave = Some((r, ratio));
            }
        }
        // An entering column no row bounds lowers the objective without
        // end, which phase one never does: its objective is at least 0.
        let (r, _) = leave?;
        let p = t[r][enter];
        for x in t[r].iter_mut() {
            *x = x.div(p)?;
        }
        rhs[r] = rhs[r].div(p)?;
        let pivot = t[r].clone();
        for s in 0..eqs {
            if s == r || t[s][enter].n == 0 {
                continue;
            }
            let f = t[s][enter];
            for (x, y) in t[s].iter_mut().zip(&pivot) {
                *x = x.sub(f.mul(*y)?)?;
            }
            rhs[s] = rhs[s].sub(f.mul(rhs[r])?)?;
        }
        let f = obj[enter];
        for (x, y) in obj.iter_mut().zip(&pivot) {
            *x = x.sub(f.mul(*y)?)?;
        }
        val = val.sub(f.mul(rhs[r])?)?;
        basis[r] = enter;
    }
    None
}

/// `l` scaled to the least integers of the same ratios.
fn integers(l: &[Q]) -> Option<Vec<i128>> {
    let mut den = 1i128;
    for q in l {
        den = (den / gcd(den, q.d).max(1)).checked_mul(q.d)?;
    }
    let ks = (l.iter())
        .map(|q| q.n.checked_mul(den / q.d))
        .collect::<Option<Vec<_>>>()?;
    let g = ks.iter().fold(0, |g, k| gcd(g, *k)).max(1);
    Some(ks.into_iter().map(|k| k / g).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(ts: &[i128], c: i128) -> Row {
        Row { ts: ts.to_vec(), c }
    }

    /// `x >= 1` and `-x >= 0` have no common point.
    #[test]
    fn two_bounds_that_cross_refute() {
        let rows = [row(&[1], -1), row(&[-1], 0)];
        let ks = refute(&rows).unwrap().unwrap();
        let sum: i128 = rows.iter().zip(&ks).map(|(r, k)| r.ts[0] * k).sum();
        let c: i128 = rows.iter().zip(&ks).map(|(r, k)| r.c * k).sum();
        assert_eq!(sum, 0);
        assert!(c < 0);
    }

    /// `x >= 0` and `y - x >= 0` hold at the origin.
    #[test]
    fn rows_with_a_point_have_no_refutation() {
        let rows = [row(&[1, 0], 0), row(&[-1, 1], 0)];
        assert_eq!(refute(&rows), Some(None));
    }

    /// A chain `x >= y + 1`, `y >= z + 1`, `z >= x` closes through all three.
    #[test]
    fn a_cycle_of_strict_steps_refutes() {
        let rows = [
            row(&[1, -1, 0], -1),
            row(&[0, 1, -1], -1),
            row(&[-1, 0, 1], 0),
        ];
        let ks = refute(&rows).unwrap().unwrap();
        assert_eq!(ks, vec![1, 1, 1]);
    }
}
