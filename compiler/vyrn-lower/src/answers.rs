//! What the logic kernel answered of each whole-body claim, by what it claims.
//!
//! A claim is a body's statements, what holds where it starts, what holds of
//! its result and what its types keep, so a body that moves, and one two
//! programs link, claims what it did before. [`ask`] proves a claim once and
//! hands out the answer after: from the process, from std's record, or from
//! the generator cache.
//!
//! std's record is `std/proofs.lock`, a row for each claim a std module makes
//! as a root, written by `VYRN_PIN=write` from proving each and held by a gate
//! that proves them again (vyrn-cli `tests/all/stdproofs.rs`). A cached answer
//! is authenticated as a generator's output is, and lies in this compiler's
//! own directory, so neither another program's file nor another compiler's
//! answer is one.

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};

use vyrn_frontend::{hash, loader, manifest};

/// How a whole-body claim came out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Found {
    Proved,
    /// A goal stays open: which check row of the statements states it, in
    /// source order, `None` where no row does.
    Open(Option<u32>),
    /// The proof is past a cap, or the model cannot read it.
    Capped,
}

/// std's record, as the compiler was built with it: a key and an answer a
/// line, sorted.
const STD: &str = include_str!("../../../std/proofs.lock");

/// The answers this process has, `None` while a thread is finding one.
static KNOWN: Mutex<Option<HashMap<String, Option<Found>>>> = Mutex::new(None);

/// Told of each answer a thread finds.
static FOUND: Condvar = Condvar::new();

/// Whether the process proves std's record ([`record`]).
static RECORDS: AtomicBool = AtomicBool::new(false);

/// The most the searches of a build's proof may read: 97 in 100 of the proofs
/// that close read less, and one that does not is given up in about a second.
const BUILD: usize = 1 << 16;

/// The most the searches of a claim's proof may read. std's record is proved
/// once for every build, so the proof of a whole body there may search as far
/// as any; one of a `part` of the checks may not, as a body has many.
pub(crate) fn most(part: bool) -> usize {
    match RECORDS.load(Ordering::Relaxed) && !part {
        true => crate::bodyproof::WORK,
        false => BUILD,
    }
}

fn known() -> MutexGuard<'static, Option<HashMap<String, Option<Found>>>> {
    KNOWN.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The answer to `claim`: a stored one, else what `prove` finds within
/// [`most`], which it stores.
pub(crate) fn ask(claim: &str, part: bool, prove: impl FnOnce(usize) -> Found) -> Found {
    let limit: &[u8] = if part { b"part" } else { b"" };
    let mut key = hash::sha256_hex_of(&[claim.as_bytes(), limit]);
    key.truncate(32);
    let mut have = known();
    // Two bodies that claim the same ask once: the second waits for the first.
    while let Some(found) = have.as_ref().and_then(|k| k.get(&key)) {
        match found {
            Some(found) => return *found,
            None => have = FOUND.wait(have).unwrap_or_else(PoisonError::into_inner),
        }
    }
    have.get_or_insert_default().insert(key.clone(), None);
    drop(have);
    let mut asking = Asking(&key, None);
    let records = RECORDS.load(Ordering::Relaxed);
    let disk = !records && !loader::gen_cache_off();
    let stored = || std_answer(&key).or_else(|| disk.then(|| cached(&key)).flatten());
    let found = match (!records).then(stored).flatten() {
        Some(found) => found,
        None => {
            let found = prove(most(part));
            if disk {
                let (file, body) = (file(&key), written(found));
                let tag = loader::gen_cache_tag(&file, body.as_bytes());
                manifest::gen_cache_put(&file, &format!("{tag} {body}"));
            }
            found
        }
    };
    asking.1 = Some(found);
    found
}

/// The claim a thread is finding the answer to, which it leaves where it
/// ends: no answer where it panics, so the next asks again.
struct Asking<'k>(&'k str, Option<Found>);

impl Drop for Asking<'_> {
    fn drop(&mut self) {
        if let Some(have) = known().as_mut() {
            match self.1 {
                Some(found) => _ = have.insert(self.0.to_string(), Some(found)),
                None => _ = have.remove(self.0),
            }
        }
        FOUND.notify_all();
    }
}

/// Proves every claim `run` makes, reading no stored answer, and returns the
/// record of them. For the process that writes or checks `std/proofs.lock`.
pub fn record(run: impl FnOnce()) -> String {
    RECORDS.store(true, Ordering::Relaxed);
    known().take();
    run();
    RECORDS.store(false, Ordering::Relaxed);
    let all: BTreeMap<String, Found> = (known().take().into_iter().flatten())
        .filter_map(|(key, found)| Some((key, found?)))
        .collect();
    let row = |(key, found): (String, Found)| format!("{key} {}\n", written(found));
    all.into_iter().map(row).collect()
}

/// The answer std's record holds for `key`.
fn std_answer(key: &str) -> Option<Found> {
    let mut rest = STD;
    while !rest.is_empty() {
        let mid = rest[..rest.len() / 2].rfind('\n').map_or(0, |i| i + 1);
        let end = rest[mid..].find('\n').map_or(rest.len(), |i| mid + i);
        let (of, answer) = rest[mid..end].split_once(' ')?;
        match key.cmp(of) {
            std::cmp::Ordering::Equal => return read(answer),
            std::cmp::Ordering::Less => rest = &rest[..mid],
            std::cmp::Ordering::Greater => rest = rest.get(end + 1..).unwrap_or(""),
        }
    }
    None
}

/// The cache entry of the claim `key`.
fn file(key: &str) -> String {
    format!("proof-{key}")
}

/// The answer the generator cache holds for `key`.
fn cached(key: &str) -> Option<Found> {
    let file = file(key);
    let entry = manifest::gen_cache_get(&file)?;
    let (tag, body) = entry.split_once(' ')?;
    (tag == loader::gen_cache_tag(&file, body.as_bytes())).then(|| read(body))?
}

/// `found` as a record writes it: `proved`, `capped`, `open`, or `open N`.
fn written(found: Found) -> String {
    match found {
        Found::Proved => "proved".into(),
        Found::Capped => "capped".into(),
        Found::Open(None) => "open".into(),
        Found::Open(Some(n)) => format!("open {n}"),
    }
}

/// Reads what [`written`] wrote.
fn read(s: &str) -> Option<Found> {
    match s.split_once(' ') {
        Some(("open", n)) => Some(Found::Open(Some(n.parse().ok()?))),
        None if s == "proved" => Some(Found::Proved),
        None if s == "capped" => Some(Found::Capped),
        None if s == "open" => Some(Found::Open(None)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn std_s_record_is_sorted_and_answers_each_of_its_keys() {
        let keys: Vec<&str> = STD.lines().filter_map(|l| l.split(' ').next()).collect();
        assert!(keys.windows(2).all(|w| w[0] < w[1]));
        for l in STD.lines() {
            let (key, answer) = l.split_once(' ').unwrap();
            assert_eq!(std_answer(key), read(answer), "{l}");
            assert_eq!(read(answer).map(written).as_deref(), Some(answer));
        }
        assert_eq!(std_answer("no such key"), None);
    }
}
