//! Functions that take and return every kind of value a declaration can name.

use std::borrow::Cow;
use std::fmt;
use std::sync::atomic::{AtomicI64, Ordering};

pub mod shapes;
pub mod waits;

pub fn narrow(a: i8, b: u8, c: i16, d: u16, e: i32, f: u32, g: u64) -> i64 {
    a as i64 + b as i64 + c as i64 + d as i64 + e as i64 + f as i64 + (g >> 32) as i64
}

pub fn half(x: f32) -> f32 {
    x / 2.0
}

pub fn flip(on: bool) -> bool {
    !on
}

pub fn nth(items: &[i64], k: usize) -> Option<&i64> {
    items.get(k)
}

pub fn double_all(items: &mut [f64]) {
    items.iter_mut().for_each(|x| *x *= 2.0);
}

pub fn add_to(total: &mut i64, n: i64) {
    *total += n;
}

pub fn trimmed(text: &str) -> &str {
    text.trim()
}

pub fn shout(text: &str) -> Cow<'_, str> {
    Cow::Owned(text.to_uppercase())
}

pub fn greeting(name: Option<&str>, times: Option<u8>) -> String {
    format!("hello {}", name.unwrap_or("nobody")).repeat(times.unwrap_or(1).into())
}

pub fn words(text: &str) -> impl Iterator<Item = usize> + '_ {
    text.split_whitespace().map(str::len)
}

pub fn first_word(text: &str) -> Option<String> {
    text.split_whitespace().next().map(Into::into)
}

#[derive(Debug)]
pub enum Wrong {
    Empty,
    Odd(usize),
}

impl fmt::Display for Wrong {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Wrong::Empty => f.write_str("there is nothing"),
            Wrong::Odd(n) => write!(f, "{n} bytes are odd"),
        }
    }
}

pub fn pairs(bytes: &[u8]) -> Result<Vec<u16>, Wrong> {
    match bytes.len() {
        0 => Err(Wrong::Empty),
        n if n % 2 == 1 => Err(Wrong::Odd(n)),
        _ => Ok(bytes.chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect()),
    }
}

pub fn check(n: i32) -> Result<(), i32> {
    if n < 0 { Err(n) } else { Ok(()) }
}

/// Takes a text that lives as long as the process, which no program has.
pub fn forever(text: &'static str) -> i64 {
    text.len() as i64
}

pub fn boom(text: &str) {
    panic!("no {text}");
}

pub fn fold(n: i64, by: impl Fn(i64, i64) -> i64) -> i64 {
    (0..n).fold(0, by)
}

/// Each word of `text` as `by` writes it.
pub fn rewrite(text: &str, by: impl Fn(&str) -> String) -> String {
    text.split(' ').map(by).collect::<Vec<_>>().join(" ")
}

/// Calls `see` with two elements of `xs` at a time. It reads `xs` after the last call.
pub fn chunks(xs: &[f64], mut see: impl FnMut(&[f64], usize)) -> f64 {
    xs.chunks(2).enumerate().for_each(|(i, c)| see(c, i));
    xs.iter().sum()
}

pub fn first(items: &[u8], is: impl Fn(u8) -> bool) -> Option<usize> {
    items.iter().position(|b| is(*b))
}

/// Keeps `by` for as long as the process lives, which no function of a program does.
pub fn keep(by: impl Fn(i64) -> i64 + 'static) -> i64 {
    by(1)
}

pub fn apart(by: impl Fn(i64) -> i64 + Send + Sync) -> i64 {
    std::thread::scope(|s| s.spawn(|| by(1)).join().unwrap())
}

static LAST: AtomicI64 = AtomicI64::new(0);

/// `n` counts, from 0 on.
pub fn made(n: i64) -> Vec<i64> {
    let items: Vec<i64> = (0..n).collect();
    LAST.store(items.as_ptr() as i64, Ordering::Relaxed);
    items
}

/// Whether `items` stand where the last `made` put its own.
pub fn is_made(items: &[i64]) -> bool {
    items.as_ptr() as i64 == LAST.load(Ordering::Relaxed)
}

static ALIVE: AtomicI64 = AtomicI64::new(0);

/// How many `Tally`s there are.
pub fn alive() -> i64 {
    ALIVE.load(Ordering::Relaxed)
}

/// A value with memory of its own.
pub struct Tally {
    name: String,
    counts: Vec<i64>,
}

impl Tally {
    pub fn new(name: &str) -> Tally {
        ALIVE.fetch_add(1, Ordering::Relaxed);
        Tally { name: name.to_string(), counts: Vec::new() }
    }

    pub fn from_counts(counts: &[i64]) -> Option<Self> {
        let mut t = (!counts.is_empty()).then(|| Tally::new("counts"))?;
        t.counts.extend(counts);
        Some(t)
    }

    pub fn add(&mut self, n: i64) -> usize {
        self.counts.push(n);
        self.counts.len()
    }

    pub fn total(&self) -> i64 {
        self.counts.iter().sum()
    }

    pub fn merge(mut self, other: Tally) -> Tally {
        self.counts.extend(&other.counts);
        self
    }

    pub fn larger<'a>(&'a self, other: Option<&'a Tally>) -> &'a str {
        match other {
            Some(o) if o.total() > self.total() => &o.name,
            _ => &self.name,
        }
    }

    pub fn visit(&self, see: impl FnOnce(&Tally) -> f32) -> f32 {
        see(self)
    }

    /// Calls `see` with this one and then with `other`.
    pub fn against(&self, other: Option<&Tally>, mut see: impl FnMut(Option<&Tally>)) {
        see(Some(self));
        see(other);
    }

    pub fn into_counts(self) -> Vec<i64> {
        self.counts.clone()
    }
}

impl Drop for Tally {
    fn drop(&mut self) {
        ALIVE.fetch_sub(1, Ordering::Relaxed);
    }
}
