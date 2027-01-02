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

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use vyrn_frontend::hash::{QuickMap, QuickSet};

use vyrn_frontend::{hash, loader, manifest};

/// How a whole-body claim came out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Found {
    /// Every goal holds where a run makes each of these checks, by their place
    /// among the statements in source order, that no search showed. Where these
    /// are all the checks there are, the other goals were not asked.
    Proved(Vec<u32>),
    /// A goal no check row states stays open.
    Open,
    /// The proof is past a cap, or the model cannot read it. No search showed
    /// these checks until then.
    Capped(Vec<u32>),
}

/// std's record, as the compiler was built with it: a key and an answer a
/// line, sorted.
const STD: &str = include_str!("../../../std/proofs.lock");

/// The answers this process has, `None` while a thread is finding one.
static KNOWN: Mutex<Option<QuickMap<String, Option<Found>>>> = Mutex::new(None);

/// Told of each answer a thread finds.
static FOUND: Condvar = Condvar::new();

/// Whether the process proves std's record ([`record`]).
static RECORDS: AtomicBool = AtomicBool::new(false);

/// What the record keeps of the claims asked while [`record`] runs.
static KEPT: Mutex<Option<Kept>> = Mutex::new(None);

struct Kept {
    keys: QuickSet<String>,
    /// std's directory, where the roots are programs that use std: only the
    /// claims of a function a file there declares are std's.
    std: Option<String>,
}

/// Whether the process records claim `key`, of a function of `file`.
fn recorded(key: &str, file: Option<&str>) -> bool {
    let mut kept = KEPT.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(kept) = kept.as_mut() else {
        return false;
    };
    let ours = match &kept.std {
        Some(dir) => file.is_some_and(|f| f.replace('\\', "/").starts_with(dir)),
        None => true,
    };
    if ours {
        kept.keys.insert(key.to_string());
    }
    ours
}

/// The most the searches of a build's proof may read: 97 in 100 of the proofs
/// that close read less, and one that does not is given up in about a second.
const BUILD: usize = 1 << 17;

/// The most the searches of one check's proof may read, a counting loop's
/// over ten times. A check that needs more is asked with its body.
const ALONE: usize = 1 << 12;

/// The most the searches of one piece's proof may read: a counting loop's reads
/// less, and most pieces that need more need what came before them.
const PIECE: usize = 1 << 9;

/// How much of what a body owes a claim asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Share {
    Whole,
    /// Some of the checks a pass removed.
    Checks,
    /// Some of the contracts it shows.
    Contracts,
    /// One check, of a reading cut to it.
    Alone,
    /// One of its goals, of a reading cut to the piece the goal stands in.
    Piece,
}

/// The most the searches of a claim's proof may read. std's record is proved
/// once for every build, so the proof of a whole body there may search as far
/// as any, and so may one of a contract, which every caller reads. One of a
/// part may search less in a build, as a body has many.
fn most(share: Share, recorded: bool) -> usize {
    match (recorded, share) {
        (true, Share::Whole | Share::Contracts) => crate::bodyproof::WORK,
        (true, Share::Checks) | (false, Share::Whole) => BUILD,
        (false, Share::Checks | Share::Contracts) => BUILD / 2,
        (_, Share::Alone) => ALONE,
        (_, Share::Piece) => PIECE,
    }
}

fn known() -> MutexGuard<'static, Option<QuickMap<String, Option<Found>>>> {
    KNOWN.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The answer to `claim`: a stored one, else what `prove` finds within
/// [`most`], which it stores.
///
/// `from` is the file of the function the claim is of, `None` for the root's.
pub(crate) fn ask(
    claim: &str,
    share: Share,
    from: Option<&str>,
    prove: impl FnOnce(usize) -> Found,
) -> Found {
    let mut key = hash::sha256_hex_of(&[claim.as_bytes(), &[share as u8]]);
    key.truncate(32);
    let recorded = recorded(&key, from);
    let mut have = known();
    // Two bodies that claim the same ask once: the second waits for the first.
    while let Some(found) = have.as_ref().and_then(|k| k.get(&key)) {
        match found {
            Some(found) => return found.clone(),
            None => have = FOUND.wait(have).unwrap_or_else(PoisonError::into_inner),
        }
    }
    have.get_or_insert_default().insert(key.clone(), None);
    drop(have);
    let mut asking = Asking(&key, None);
    let records = RECORDS.load(Ordering::Relaxed);
    // A page has no disk (`vyrn-play`).
    let disk = !records && !cfg!(target_os = "unknown") && !loader::gen_cache_off();
    let stored = || std_answer(&key).or_else(|| disk.then(|| cached(&key)).flatten());
    let found = match (!records).then(stored).flatten() {
        Some(found) => found,
        None => {
            let found = prove(most(share, recorded));
            if disk {
                let (file, body) = (file(&key), written(&found));
                let tag = loader::gen_cache_tag(&file, body.as_bytes());
                manifest::gen_cache_put(&file, &format!("{tag} {body}"));
            }
            found
        }
    };
    asking.1 = Some(found.clone());
    found
}

/// The claim a thread is finding the answer to, which it leaves where it
/// ends: no answer where it panics, so the next asks again.
struct Asking<'k>(&'k str, Option<Found>);

impl Drop for Asking<'_> {
    fn drop(&mut self) {
        if let Some(have) = known().as_mut() {
            match self.1.take() {
                Some(found) => _ = have.insert(self.0.to_string(), Some(found)),
                None => _ = have.remove(self.0),
            }
        }
        FOUND.notify_all();
    }
}

/// The record of std's claims, each proved with no stored answer read:
/// those `modules` makes, over std's own modules, and those `uses` makes of
/// the functions declared under the directory `std`, over programs that call
/// its generic ones. For the process that writes or checks `std/proofs.lock`.
pub fn record(modules: impl FnOnce(), std: &str, uses: impl FnOnce()) -> String {
    let keep = |std, keys| {
        *KEPT.lock().unwrap_or_else(PoisonError::into_inner) = Some(Kept { keys, std });
    };
    let take = || {
        let kept = KEPT.lock().unwrap_or_else(PoisonError::into_inner).take();
        kept.map(|k| k.keys).unwrap_or_default()
    };
    RECORDS.store(true, Ordering::Relaxed);
    known().take();
    keep(None, QuickSet::default());
    modules();
    let own = take();
    keep(Some(format!("{std}/")), own);
    uses();
    let keys = take();
    RECORDS.store(false, Ordering::Relaxed);
    let all: BTreeMap<String, Found> = (known().take().into_iter().flatten())
        .filter(|(key, _)| keys.contains(key))
        .filter_map(|(key, found)| Some((key, found?)))
        .collect();
    let row = |(key, found): (String, Found)| format!("{key} {}\n", written(&found));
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

/// `found` as a record writes it: `proved`, `open` or `capped`, and the place
/// of each check it leaves out.
fn written(found: &Found) -> String {
    let (word, but) = match found {
        Found::Proved(but) => ("proved", &but[..]),
        Found::Open => ("open", &[][..]),
        Found::Capped(but) => ("capped", &but[..]),
    };
    but.iter().fold(word.into(), |s, n| format!("{s} {n}"))
}

/// Reads what [`written`] wrote.
fn read(s: &str) -> Option<Found> {
    let mut words = s.split(' ');
    let word = words.next()?;
    let but: Option<Vec<u32>> = words.map(|n| n.parse().ok()).collect();
    match (word, but?) {
        ("proved", but) => Some(Found::Proved(but)),
        ("open", but) if but.is_empty() => Some(Found::Open),
        ("capped", but) => Some(Found::Capped(but)),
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
            assert_eq!(read(answer).as_ref().map(written).as_deref(), Some(answer));
        }
        assert_eq!(std_answer("no such key"), None);
    }
}
