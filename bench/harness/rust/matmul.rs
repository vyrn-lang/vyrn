// Matmul::Single, from LangArena by Konstantin Makarchev (MIT, see THIRD-PARTY-NOTICES.md).
//
// A transcription of examples/matmul.vyrn. N is the first argument.

type Matrix = Vec<Vec<f64>>;

fn zeros(n: usize) -> Matrix {
    vec![vec![0.0; n]; n]
}

fn generate(n: usize) -> Matrix {
    let scale = 1.0 / (n * n) as f64;
    let mut m = zeros(n);
    for i in 0..n {
        for j in 0..n {
            m[i][j] = scale * (i as f64 - j as f64) * (i + j) as f64;
        }
    }
    m
}

fn transpose(m: &Matrix) -> Matrix {
    let mut t = zeros(m.len());
    for i in 0..m.len() {
        for j in 0..m.len() {
            t[j][i] = m[i][j];
        }
    }
    t
}

fn dot(a: &[f64], b: &[f64]) -> f64 {
    let mut sum = 0.0;
    for i in 0..a.len() {
        sum += a[i] * b[i];
    }
    sum
}

fn multiply(a: &Matrix, b: &Matrix) -> Matrix {
    let columns = transpose(b);
    let mut c = zeros(a.len());
    for i in 0..a.len() {
        for j in 0..a.len() {
            c[i][j] = dot(&a[i], &columns[j]);
        }
    }
    c
}

fn main() {
    let order: i64 = std::env::args().nth(1).and_then(|a| a.parse().ok()).expect("N");
    let n = order as usize;
    println!("center {:.7}", multiply(&generate(n), &generate(n))[n / 2][n / 2]);
}
