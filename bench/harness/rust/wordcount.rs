// Etc::Words, from LangArena by Konstantin Makarchev (MIT, see THIRD-PARTY-NOTICES.md).
//
// A transcription of examples/wordcount.vyrn. N is the first argument.

use std::collections::HashMap;

struct Random {
    last: i64,
}

impl Random {
    fn below(&mut self, max: i64) -> i64 {
        self.last = (self.last * 3877 + 29573) % 139968;
        self.last * max / 139968
    }
}

fn sample_text(words: i64) -> String {
    let mut random = Random { last: 42 };
    let mut text = String::new();
    for i in 0..words {
        if i > 0 {
            text.push(' ');
        }
        let length = random.below(4) + random.below(3) + 3;
        for _ in 0..length {
            text.push((b'a' + random.below(26) as u8) as char);
        }
    }
    text
}

/// The most frequent word, its count and the number of distinct words.
fn count_words(text: &str) -> (&str, i64, i64) {
    let mut counts: HashMap<&str, i64> = HashMap::new();
    for word in text.split_whitespace() {
        *counts.entry(word).or_insert(0) += 1;
    }
    let mut top = ("", 0);
    for (&word, &count) in &counts {
        if count > top.1 {
            top = (word, count);
        }
    }
    (top.0, top.1, counts.len() as i64)
}

fn main() {
    let order: i64 = std::env::args().nth(1).and_then(|a| a.parse().ok()).expect("N");
    let text = sample_text(50_000);
    let mut total = 0;
    for r in 0..order {
        let (word, count, distinct) = count_words(&text);
        total += count + distinct;
        if r == 0 {
            println!("{word} {count} of {distinct}");
        }
    }
    println!("total {total}");
}
