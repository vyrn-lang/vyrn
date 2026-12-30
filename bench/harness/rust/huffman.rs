// Compress::HuffEncode and Compress::HuffDecode, from LangArena by Konstantin Makarchev (MIT, see THIRD-PARTY-NOTICES.md).
//
// A transcription of examples/huffman.vyrn. N is the first argument.

use std::cmp::Reverse;
use std::collections::BinaryHeap;

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Tree {
    Leaf(u8),
    Fork(Box<Tree>, Box<Tree>),
}

struct Codes {
    bits: Vec<i64>,
    lengths: Vec<i64>,
}

fn sample_bytes(n: usize) -> Vec<u8> {
    b"ABRACADABRA".iter().copied().cycle().take(n).collect()
}

fn plant(data: &[u8]) -> Tree {
    let mut counts = vec![0i64; 256];
    for &b in data {
        counts[b as usize] += 1;
    }
    // By count, then by the least byte below; the tree itself never decides.
    let mut heap = BinaryHeap::new();
    for i in 0..256 {
        if counts[i] > 0 {
            heap.push(Reverse((counts[i], i as u8, Tree::Leaf(i as u8))));
        }
    }
    while let Some(Reverse((a_count, a_first, a))) = heap.pop() {
        let Some(Reverse((b_count, b_first, b))) = heap.pop() else {
            return a;
        };
        heap.push(Reverse((a_count + b_count, a_first.min(b_first), Tree::Fork(Box::new(a), Box::new(b)))));
    }
    Tree::Leaf(0)
}

fn fill(codes: &mut Codes, t: &Tree, bits: i64, length: i64) {
    match t {
        Tree::Leaf(byte) => {
            codes.bits[*byte as usize] = bits;
            codes.lengths[*byte as usize] = length;
        }
        Tree::Fork(left, right) => {
            fill(codes, left, bits << 1, length + 1);
            fill(codes, right, bits << 1 | 1, length + 1);
        }
    }
}

fn encode(data: &[u8], tree: &Tree) -> Vec<u8> {
    let mut codes = Codes { bits: vec![0; 256], lengths: vec![0; 256] };
    fill(&mut codes, tree, 0, 0);
    let mut out = Vec::new();
    let (mut current, mut held) = (0i64, 0);
    for &b in data {
        let bits = codes.bits[b as usize];
        let mut i = codes.lengths[b as usize];
        while i > 0 {
            i -= 1;
            current = current << 1 | bits >> i & 1;
            held += 1;
            if held == 8 {
                out.push(current as u8);
                current = 0;
                held = 0;
            }
        }
    }
    if held > 0 {
        out.push((current << (8 - held)) as u8);
    }
    out
}

struct Step {
    zero: i64,
    one: i64,
}

/// The places a decoder goes from each fork: another fork, or the byte b as -1 - b.
fn flatten(t: &Tree, steps: &mut Vec<Step>) -> i64 {
    match t {
        Tree::Leaf(byte) => -1 - *byte as i64,
        Tree::Fork(left, right) => {
            let at = steps.len();
            steps.push(Step { zero: 0, one: 0 });
            steps[at].zero = flatten(left, steps);
            steps[at].one = flatten(right, steps);
            at as i64
        }
    }
}

fn decode(data: &[u8], tree: &Tree, count: usize) -> Vec<u8> {
    let mut steps = Vec::new();
    let root = flatten(tree, &mut steps);
    let mut out = Vec::new();
    let mut at = root;
    for &b in data {
        for i in 0..8 {
            let step = &steps[at as usize];
            at = if b >> (7 - i) & 1 == 0 { step.zero } else { step.one };
            if at < 0 {
                out.push((-1 - at) as u8);
                if out.len() == count {
                    return out;
                }
                at = root;
            }
        }
    }
    out
}

fn main() {
    let order: i64 = std::env::args().nth(1).and_then(|a| a.parse().ok()).expect("N");
    let data = sample_bytes(1_000_000);
    let (mut packed, mut restored) = (0, 0);
    for _ in 0..order {
        let tree = plant(&data);
        let code = encode(&data, &tree);
        packed += code.len();
        if decode(&code, &tree, data.len()) == data {
            restored += 1;
        }
    }
    println!("packed {packed} restored {restored}");
}
