// A transcription of bench/harness/vyrn/liveorders.vyrn. N is the first argument.

use std::time::Instant;

struct Order {
    #[allow(dead_code)]
    id: i64,
    buyer: String,
    items: Vec<i64>,
}

fn order_of(id: i64) -> Order {
    Order { id, buyer: format!("buyer {}", id % 9973), items: vec![id % 7, id % 11, id % 13, id % 17] }
}

fn main() {
    let n: i64 = std::env::args().nth(1).and_then(|n| n.parse().ok()).unwrap_or(10);
    let size = n * 1000;
    let mut live: Vec<Order> = (0..size).map(order_of).collect();
    let mut times = Vec::new();
    let mut sum = 0;
    let mut next = size;
    for _ in 0..n * 3 {
        let start = Instant::now();
        for _ in 0..1000 {
            let o = &mut live[(next % size) as usize];
            sum += o.items[2] + o.buyer.len() as i64;
            *o = order_of(next);
            next += 1;
        }
        times.push(start.elapsed().as_nanos());
    }
    println!("sum {sum}");
    times.sort();
    eprintln!("step p50 {} p999 {} max {} ns", times[times.len() / 2], times[times.len() * 999 / 1000], times[times.len() - 1]);
}
