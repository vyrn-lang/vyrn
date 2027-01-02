// A transcription of examples/matrixlanes.vyrn with the SSE2 and NEON functions
// of the standard library, two numbers at a time. N is the first argument, a
// multiple of 8.

#[cfg(target_arch = "aarch64")]
use std::arch::aarch64::{vaddq_f64 as add, vgetq_lane_f64, vld1q_f64 as load, vmulq_f64 as mul, vdupq_n_f64 as splat};
#[cfg(target_arch = "x86_64")]
use std::arch::x86_64::{_mm_add_pd as add, _mm_loadu_pd as load, _mm_mul_pd as mul, _mm_set1_pd as splat, _mm_storeu_pd};

type Matrix = Vec<Vec<f64>>;

fn generate(n: usize) -> Matrix {
    let scale = 1.0 / (n * n) as f64;
    (0..n).map(|i| (0..n).map(|j| scale * (i as f64 - j as f64) * (i + j) as f64).collect()).collect()
}

fn transpose(m: &Matrix) -> Matrix {
    (0..m.len()).map(|j| m.iter().map(|row| row[j]).collect()).collect()
}

fn dot(a: &[f64], b: &[f64]) -> f64 {
    // Every `load` reads two numbers of a piece of eight.
    unsafe {
        let mut sums = [splat(0.0); 4];
        for (x, y) in a.chunks_exact(8).zip(b.chunks_exact(8)) {
            for (k, sum) in sums.iter_mut().enumerate() {
                *sum = add(*sum, mul(load(x.as_ptr().add(2 * k)), load(y.as_ptr().add(2 * k))));
            }
        }
        let (low, high) = (add(sums[0], sums[2]), add(sums[1], sums[3]));
        let mut lanes = [0.0; 4];
        #[cfg(target_arch = "x86_64")]
        {
            _mm_storeu_pd(lanes.as_mut_ptr(), low);
            _mm_storeu_pd(lanes.as_mut_ptr().add(2), high);
        }
        #[cfg(target_arch = "aarch64")]
        {
            lanes = [vgetq_lane_f64::<0>(low), vgetq_lane_f64::<1>(low), vgetq_lane_f64::<0>(high), vgetq_lane_f64::<1>(high)];
        }
        lanes[0] + lanes[1] + (lanes[2] + lanes[3])
    }
}

fn main() {
    let n: usize = std::env::args().nth(1).and_then(|n| n.parse().ok()).unwrap_or(104);
    let (a, columns) = (generate(n), transpose(&generate(n)));
    let c: Matrix = a.iter().map(|row| columns.iter().map(|column| dot(row, column)).collect()).collect();
    println!("center {:.7}", c[n / 2][n / 2]);
}
