// A transcription of examples/measurements.vyrn. Lines come on standard input.

use std::collections::HashMap;
use std::io::{self, BufRead, Write};

struct Station {
    low: i64,
    high: i64,
    sum: i64,
    count: i64,
}

fn tenths(text: &str) -> i64 {
    let digits = text.bytes().filter(u8::is_ascii_digit);
    let n = digits.fold(0, |n, b| n * 10 + i64::from(b - b'0'));
    if text.starts_with('-') { -n } else { n }
}

fn degrees(t: i64) -> String {
    format!("{}{}.{}", if t < 0 { "-" } else { "" }, t.abs() / 10, t.abs() % 10)
}

fn main() -> io::Result<()> {
    let mut stations: HashMap<String, Station> = HashMap::new();
    let mut input = io::stdin().lock();
    let mut line = String::new();
    while input.read_line(&mut line)? > 0 {
        if let Some((name, text)) = line.trim_end().split_once(';') {
            let t = tenths(text);
            match stations.get_mut(name) {
                Some(s) => {
                    s.low = s.low.min(t);
                    s.high = s.high.max(t);
                    s.sum += t;
                    s.count += 1;
                }
                None => {
                    stations.insert(name.to_string(), Station { low: t, high: t, sum: t, count: 1 });
                }
            }
        }
        line.clear();
    }
    let mut rows: Vec<_> = stations.iter().collect();
    rows.sort_by_key(|(name, _)| *name);
    let mut out = io::BufWriter::new(io::stdout().lock());
    for (name, s) in rows {
        let mean = (s.sum * 2 + s.count).div_euclid(s.count * 2);
        writeln!(out, "{name} {} {} {}", degrees(s.low), degrees(mean), degrees(s.high))?;
    }
    Ok(())
}
