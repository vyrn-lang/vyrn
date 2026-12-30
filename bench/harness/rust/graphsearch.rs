// Graph::BFS and Graph::AStar, from LangArena by Konstantin Makarchev (MIT, see THIRD-PARTY-NOTICES.md).
//
// A transcription of examples/graphsearch.vyrn. N is the first argument.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, VecDeque};

struct Random {
    last: i64,
}

impl Random {
    fn below(&mut self, max: i64) -> i64 {
        self.last = (self.last * 3877 + 29573) % 139968;
        self.last * max / 139968
    }
}

type Graph = Vec<Vec<i64>>;

fn sample_graph(places: i64, jumps: i64, reach: i64) -> Graph {
    let mut random = Random { last: 42 };
    let mut g: Graph = vec![Vec::new(); places as usize];
    let connect = |g: &mut Graph, a: i64, b: i64| {
        g[a as usize].push(b);
        g[b as usize].push(a);
    };
    for i in 1..places {
        connect(&mut g, i, i - 1);
    }
    for a in 0..places {
        for _ in 0..random.below(jumps) {
            let b = a + random.below(reach) - reach / 2;
            if b >= 0 && b < places && b != a {
                connect(&mut g, a, b);
            }
        }
    }
    g
}

fn breadth_first(g: &Graph, start: i64, target: i64) -> Option<i64> {
    let mut seen = vec![false; g.len()];
    let mut queue = VecDeque::from([(start, 0)]);
    seen[start as usize] = true;
    while let Some((place, distance)) = queue.pop_front() {
        for &b in &g[place as usize] {
            if b == target {
                return Some(distance + 1);
            }
            if !seen[b as usize] {
                seen[b as usize] = true;
                queue.push_back((b, distance + 1));
            }
        }
    }
    None
}

fn a_star(g: &Graph, start: i64, target: i64) -> Option<i64> {
    let mut walked = vec![i64::MAX; g.len()];
    walked[start as usize] = 0;
    // By the distance walked and the least that is left, then by place.
    let mut open = BinaryHeap::from([Reverse((target - start, start))]);
    while let Some(Reverse((_, place))) = open.pop() {
        if place == target {
            return Some(walked[target as usize]);
        }
        let distance = walked[place as usize] + 1;
        for &b in &g[place as usize] {
            if distance < walked[b as usize] {
                walked[b as usize] = distance;
                open.push(Reverse((distance + target - b, b)));
            }
        }
    }
    None
}

fn main() {
    let order: i64 = std::env::args().nth(1).and_then(|a| a.parse().ok()).expect("N");
    let places = 50_000;
    let g = sample_graph(places, 20, 1000);
    let (mut wide, mut direct) = (0, 0);
    for _ in 0..order {
        wide += breadth_first(&g, 0, places - 1).unwrap_or(0);
        direct += a_star(&g, 0, places - 1).unwrap_or(0);
    }
    println!("breadth first {wide} A* {direct}");
}
