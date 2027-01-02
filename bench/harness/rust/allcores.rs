// A transcription of examples/allcores.vyrn: a thread per core, each taking the
// next row that none has. N is the first argument.

use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::thread;

fn steps_at(x: f64, y: f64) -> u64 {
    let (mut a, mut b) = (0.0, 0.0);
    for step in 0..500 {
        let (aa, bb) = (a * a, b * b);
        if aa + bb > 4.0 {
            return step;
        }
        b = 2.0 * a * b + y;
        a = aa - bb + x;
    }
    500
}

fn steps_in(y: usize, size: usize) -> u64 {
    let wide = size as f64;
    let y = 2.0 * y as f64 / wide - 1.0;
    (0..size).map(|x| steps_at(3.0 * x as f64 / wide - 2.0, y)).sum()
}

fn main() {
    let size: usize = std::env::args().nth(1).and_then(|n| n.parse().ok()).unwrap_or(100);
    let next = AtomicUsize::new(0);
    let rows = || {
        let mut sum = 0;
        loop {
            let y = next.fetch_add(1, Relaxed);
            if y >= size {
                return sum;
            }
            sum += steps_in(y, size);
        }
    };
    let cores = thread::available_parallelism().map_or(1, |n| n.get());
    let sum: u64 = thread::scope(|s| {
        let threads: Vec<_> = (0..cores).map(|_| s.spawn(rows)).collect();
        threads.into_iter().map(|t| t.join().unwrap()).sum()
    });
    println!("steps {sum}");
}
