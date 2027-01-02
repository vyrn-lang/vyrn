//! One file that holds many entries of the generator cache. Opening a file is
//! the slow part of reading a small one, about 0.02 ms on Windows, and a check
//! reads an interface entry for each std module it reaches.
//!
//! An entry's key names the text it was made from, so a packed copy is never
//! stale, and its reader checks its tag as it checks a file's. The pack is a
//! copy: a build that loses it reads the files and writes it again.

use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

/// The pack's name in a build's directory, and the word its first line opens with.
const NAME: &str = "pack-interfaces";

/// The pack's size from which a write starts it again with its own entries
/// alone, so that edits of std do not grow it for ever.
const MOST: u64 = 4 << 20;

/// An open pack.
struct Pack {
    file: std::fs::File,
    /// A line for each entry, its key and its length, in the entries' order.
    index: String,
    /// Where the first entry starts in the file.
    start: u64,
}

impl Pack {
    /// The pack at `path`: a line with the index's length, the index, then the
    /// entries. `None` for a missing or broken file.
    fn open(path: &Path) -> Option<Pack> {
        let mut file = std::fs::File::open(path).ok()?;
        let whole = file.metadata().ok()?.len();
        // Most indexes fit the first read.
        let mut head = Vec::with_capacity(1 << 14);
        (&mut file).take(1 << 14).read_to_end(&mut head).ok()?;
        let line = head.iter().position(|b| *b == b'\n')?;
        let size: u64 = (std::str::from_utf8(&head[..line]).ok()?)
            .strip_prefix(NAME)?
            .trim()
            .parse()
            .ok()?;
        let start = (line as u64 + 1)
            .checked_add(size)
            .filter(|s| *s <= whole)?;
        let more = start.saturating_sub(head.len() as u64);
        (&mut file).take(more).read_to_end(&mut head).ok()?;
        head.truncate(usize::try_from(start).ok()?);
        head.drain(..=line);
        let index = String::from_utf8(head).ok()?;
        let pack = Pack { file, index, start };
        let end = pack.entries().last().map_or(start, |(_, at, len)| at + len);
        (end == whole).then_some(pack)
    }

    /// Each entry's key, place in the file and length. Ends at a broken line.
    fn entries(&self) -> impl Iterator<Item = (&str, u64, u64)> {
        let mut at = self.start;
        self.index.lines().map_while(move |l| {
            let (key, len) = l.split_once(' ')?;
            let (from, len) = (at, len.parse().ok()?);
            at = at.checked_add(len)?;
            Some((key, from, len))
        })
    }

    /// The entry under `key`.
    fn read(&mut self, key: &str) -> Option<String> {
        let (_, at, len) = self.entries().find(|(k, ..)| *k == key)?;
        self.file.seek(SeekFrom::Start(at)).ok()?;
        let mut text = String::with_capacity(usize::try_from(len).ok()?);
        (&mut self.file).take(len).read_to_string(&mut text).ok()?;
        (text.len() as u64 == len).then_some(text)
    }

    /// The bytes [`Pack::open`] reads `entries` from.
    fn bytes(entries: &[(String, String)]) -> Vec<u8> {
        let index: String = (entries.iter())
            .map(|(k, v)| format!("{k} {}\n", v.len()))
            .collect();
        let mut out = format!("{NAME} {}\n{index}", index.len()).into_bytes();
        for (_, v) in entries {
            let _ = out.write_all(v.as_bytes());
        }
        out
    }
}

/// The packed entries of one directory, and those read or written beside the
/// pack since.
struct Packed {
    path: PathBuf,
    pack: Option<Pack>,
    beside: Vec<(String, String)>,
}

impl Packed {
    fn new(dir: &Path) -> Packed {
        let path = dir.join(NAME);
        let pack = Pack::open(&path);
        Packed {
            path,
            pack,
            beside: Vec::new(),
        }
    }

    /// The entry under `key`, from the pack or else from its file.
    fn get(&mut self, key: &str) -> Option<String> {
        if let Some(text) = self.pack.as_mut().and_then(|p| p.read(key)) {
            return Some(text);
        }
        let text = std::fs::read_to_string(self.path.with_file_name(key)).ok()?;
        self.keep(key, &text);
        Some(text)
    }

    /// Takes `text` as the entry under `key` for the next [`Packed::save`].
    fn keep(&mut self, key: &str, text: &str) {
        self.beside.retain(|(k, _)| k != key);
        self.beside.push((key.to_string(), text.to_string()));
    }

    /// Writes the pack again with the entries it lacked. Another process may
    /// have written it since, so its entries are read anew. Of two that write
    /// at once one wins, and the other's entries come with a later write.
    fn save(&mut self) {
        if self.beside.is_empty() {
            return;
        }
        let mut entries = std::mem::take(&mut self.beside);
        let small = std::fs::metadata(&self.path).is_ok_and(|m| m.len() < MOST);
        if let Some(mut now) = small.then(|| Pack::open(&self.path)).flatten() {
            let keys: Vec<String> = now.entries().map(|(k, ..)| k.to_string()).collect();
            for k in keys {
                if entries.iter().all(|(e, _)| *e != k) {
                    entries.extend(now.read(&k).map(|text| (k, text)));
                }
            }
        }
        // A file that is open can not be replaced everywhere.
        self.pack = None;
        let _ = crate::manifest::write_whole(&self.path, &Pack::bytes(&entries));
        self.pack = Pack::open(&self.path);
    }
}

/// Whether this process has asked for a packed entry.
static USED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Runs `f` on the packed entries of this build, if a process that panicked in
/// it left them whole.
fn with<R>(f: impl FnOnce(&mut Packed) -> R) -> Option<R> {
    static PACKED: OnceLock<Mutex<Packed>> = OnceLock::new();
    USED.store(true, std::sync::atomic::Ordering::Relaxed);
    let p = PACKED.get_or_init(|| Mutex::new(Packed::new(crate::manifest::gen_build_dir())));
    p.lock().ok().map(|mut p| f(&mut p))
}

/// Whether the entry under `key` belongs in the pack: a key that names all it
/// was made from.
pub(crate) fn holds(key: &str) -> bool {
    key.starts_with("interface-")
}

/// The entry under `key`.
pub(crate) fn get(key: &str) -> Option<String> {
    with(|p| p.get(key)).flatten()
}

/// Notes that `text` was written as the entry under `key`.
pub(crate) fn keep(key: &str, text: &str) {
    with(|p| p.keep(key, text));
}

/// Writes the entries this process read or wrote beside the pack into it. A
/// load calls this once it has read its modules.
pub(crate) fn save() {
    if USED.load(std::sync::atomic::Ordering::Relaxed) {
        with(Packed::save);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("vyrn-pack-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn a_pack_answers_what_its_files_held() {
        let d = dir("answers");
        let long = "a line\n".repeat(9000);
        for (k, v) in [
            ("interface-a", "one"),
            ("interface-b", &long),
            ("interface-c", ""),
        ] {
            std::fs::write(d.join(k), v).unwrap();
        }
        let mut p = Packed::new(&d);
        assert_eq!(p.get("interface-a").as_deref(), Some("one"));
        assert_eq!(p.get("interface-b").as_deref(), Some(&*long));
        p.save();
        // A second process adds what the first did not read.
        let mut q = Packed::new(&d);
        assert_eq!(q.get("interface-c").as_deref(), Some(""));
        q.save();
        for k in ["interface-a", "interface-b", "interface-c"] {
            std::fs::remove_file(d.join(k)).unwrap();
        }
        let mut r = Packed::new(&d);
        assert_eq!(r.get("interface-a").as_deref(), Some("one"));
        assert_eq!(r.get("interface-b").as_deref(), Some(&*long));
        assert_eq!(r.get("interface-c").as_deref(), Some(""));
        assert_eq!(r.get("interface-d"), None);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_written_entry_replaces_the_packed_one_and_a_broken_pack_is_none() {
        let d = dir("replaces");
        let mut p = Packed::new(&d);
        p.keep("interface-a", "old");
        p.save();
        p.keep("interface-a", "new");
        p.save();
        assert_eq!(Packed::new(&d).get("interface-a").as_deref(), Some("new"));
        let whole = std::fs::read(d.join(NAME)).unwrap();
        for cut in [0, 5, 18, 24, whole.len() - 1] {
            std::fs::write(d.join(NAME), &whole[..cut]).unwrap();
            assert_eq!(Packed::new(&d).get("interface-a"), None, "{cut}");
        }
        for bad in [
            "pack-interfaces 99999999999999999999\n",
            "pack-interfaces 14\ninterface-a 99",
        ] {
            std::fs::write(d.join(NAME), bad).unwrap();
            assert_eq!(Packed::new(&d).get("interface-a"), None, "{bad}");
        }
        let _ = std::fs::remove_dir_all(&d);
    }
}
