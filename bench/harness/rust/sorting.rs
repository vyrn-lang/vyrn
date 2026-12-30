// Sort::Self, from LangArena by Konstantin Makarchev (MIT, see THIRD-PARTY-NOTICES.md).
//
// A transcription of examples/sorting.vyrn. N is the first argument.

struct Random {
    last: i64,
}

impl Random {
    fn below(&mut self, max: i64) -> i64 {
        self.last = (self.last * 3877 + 29573) % 139968;
        self.last * max / 139968
    }
}

fn numbers(n: i64) -> Vec<i64> {
    let mut random = Random { last: 42 };
    (0..n).map(|_| random.below(1_000_000)).collect()
}

fn checksum(xs: &[i64], rounds: i64) -> u32 {
    let mut random = Random { last: 42 };
    let mut sum = 0u32;
    for _ in 0..rounds {
        sum = sum.wrapping_add(xs[random.below(xs.len() as i64) as usize] as u32);
        let mut ys = xs.to_vec();
        ys.sort();
        sum = sum.wrapping_add(ys[random.below(ys.len() as i64) as usize] as u32);
    }
    sum
}

fn main() {
    let order: i64 = std::env::args().nth(1).and_then(|a| a.parse().ok()).expect("N");
    println!("checksum {}", checksum(&numbers(400_000), order));
}
