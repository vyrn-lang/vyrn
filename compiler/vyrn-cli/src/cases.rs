//! The runs of a test that asks for values (`std/test/values`): many runs with other values
//! each, the smallest values that still fail, and `vyrn test --fuzz`.
//!
//! A case is a list of choices, each a number whose simplest form is 0. What a choice means
//! only the module knows. So nothing here knows a type: a case gets simpler by removing
//! choices and by making them smaller.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use vyrn_cli::wasmrun::Resident;
use vyrn_codegen::wasm::Compared;
use vyrn_frontend::lexer::Tok;
use vyrn_frontend::loader::{
    CASE_BEGIN, CASE_FORGET, CASE_GIVE, CASE_RENEW, CASE_SWAP, CASE_SWAP_TEXT, CASE_WORD,
};

/// How many cases a test gets that no mark gives another number.
pub(super) const CASES: u32 = 100;

/// How many runs the search for the smallest failing case takes at most, and how long.
const SHRINKS: u32 = 3000;
const SHRINK_TIME: Duration = Duration::from_secs(10);

/// How many cases in a row may meet no rule before the test fails for it, per case asked for.
const LEFT_OUT: u32 = 10;

/// What a case starts from.
pub(super) struct Given<'a> {
    choices: &'a [u64],
    /// The places in `choices` that are chosen anew. The module knows which values of a type
    /// code often forgets, and this file does not.
    renewed: &'a [usize],
    /// A value to change to what the code compared it with.
    swap: Option<&'a Swap>,
    /// Where the choices after `choices` come from. Without one each is 0.
    seed: Option<u64>,
    /// How large the values may get, 0 to 100.
    size: i64,
    /// Whether the case keeps its values as code.
    show: bool,
}

impl Given<'_> {
    pub(super) fn tell(&self, res: &mut Resident) -> Result<(), String> {
        res.order(CASE_FORGET, &[])?;
        for c in self.choices {
            res.order(CASE_GIVE, &[*c as i64])?;
        }
        for at in self.renewed {
            res.order(CASE_RENEW, &[*at as i64])?;
        }
        if let Some(swap) = self.swap {
            swap.tell(res)?;
        }
        let seed = self.seed.map_or(-1, |s| (s >> 1) as i64);
        res.order(CASE_BEGIN, &[seed, self.size, i64::from(self.show)])
    }
}

/// The two sides of a comparison that differed while a case ran.
#[derive(Clone, PartialEq, Eq, Hash)]
pub(super) enum Seen {
    /// The bits of two whole numbers.
    Numbers(u64, u64),
    /// The bits of two floats.
    Floats(u64, u64),
    /// Two texts. A key that a map looked for stands on both sides.
    Texts(Text, Text),
}

/// A text that a comparison kept: all of it, or its start if it is `cut`.
#[derive(Clone, PartialEq, Eq, Hash)]
pub(super) struct Text {
    is: String,
    cut: bool,
}

/// A value to change in the next case: the left side of `seen` to the right one.
#[derive(Clone)]
pub(super) struct Swap {
    seen: Seen,
    /// The place of a choice: the first value of that kind made there or after it changes. Without one, each value
    /// equal to the left side does.
    at: Option<usize>,
}

impl Swap {
    fn tell(&self, res: &mut Resident) -> Result<(), String> {
        let at = self.at.map_or(-1, |at| at as i64);
        let (kind, from, to) = match &self.seen {
            Seen::Numbers(from, to) => (1, *from, *to),
            Seen::Floats(from, to) => (2, *from, *to),
            Seen::Texts(from, to) => {
                for (side, text) in [from, to].into_iter().enumerate() {
                    for c in text.is.chars() {
                        res.order(CASE_SWAP_TEXT, &[i64::from(u32::from(c)), side as i64])?;
                    }
                }
                (3, u64::from(from.cut), 0)
            }
        };
        res.order(CASE_SWAP, &[kind, from as i64, to as i64, at])
    }
}

impl Seen {
    /// The comparison with its sides the other way round.
    fn turned(&self) -> Seen {
        match self.clone() {
            Seen::Numbers(a, b) => Seen::Numbers(b, a),
            Seen::Floats(a, b) => Seen::Floats(b, a),
            Seen::Texts(a, b) => Seen::Texts(b, a),
        }
    }

    /// Whether all of the right side is known, so that a value can become it.
    fn known(&self) -> bool {
        !matches!(self, Seen::Texts(_, to) if to.cut)
    }

    /// The same with a number beside the right side: `<` holds there and not at the side.
    fn beside(&self, up: bool) -> Seen {
        let by = |n: u64| n.wrapping_add(if up { 1 } else { u64::MAX });
        match self.clone() {
            Seen::Numbers(a, b) => Seen::Numbers(a, by(b)),
            Seen::Floats(a, b) => Seen::Floats(a, by(b)),
            texts => texts,
        }
    }
}

/// The comparisons of a module that keeps what they compared
/// ([`vyrn_codegen::wasm::Module::keep_compared`]).
#[derive(Default)]
pub(super) struct Sites {
    /// Each comparison, and whether the project's own code has it.
    all: Vec<(Compared, bool)>,
    /// Where their places start.
    from: usize,
}

/// The most comparisons of one case that the next ones learn from.
const MOST_SEEN: usize = 64;

impl Sites {
    /// The comparisons that `rows` names, of which `own` says whose they are. Their places
    /// follow `counters` line counters.
    pub(super) fn of(rows: &str, own: Vec<bool>, counters: usize) -> Sites {
        let kinds = rows.lines().flat_map(|row| row.split('\t').skip(1));
        Sites {
            all: kinds.filter_map(Compared::of).zip(own).collect(),
            from: counters * 8,
        }
    }

    /// What the comparisons of the project's own code did since the last call: which ran, and
    /// of those which met equal and which different sides, as [`Case::lines`] holds it, and the
    /// last different sides of each.
    pub(super) fn take(&self, res: &mut Resident) -> (Vec<u32>, Vec<Seen>) {
        let bytes = self.all.iter().map(|(k, _)| k.bytes() as usize).sum();
        let kept = res.take_compared(self.from, bytes);
        let (mut ran, mut seen) = (Vec::new(), Vec::new());
        let mut rest = &kept[..];
        for (nth, (kind, own)) in self.all.iter().enumerate() {
            let Some((place, after)) = rest.split_at_checked(kind.bytes() as usize) else {
                break;
            };
            rest = after;
            let (runs, pairs) = (word(place, 0), word(place, 8));
            if runs == 0 || !own {
                continue;
            }
            let before = seen.len();
            let side = kind.side() as usize;
            let ring = place[16..].chunks_exact(2 * side);
            for pair in ring.take(pairs.min(u64::from(kind.pairs())) as usize) {
                let (a, b) = pair.split_at(side);
                let both = match kind {
                    Compared::Int { .. } => Some(Seen::Numbers(word(a, 0), word(b, 0))),
                    Compared::Float => Some(Seen::Floats(word(a, 0), word(b, 0))),
                    Compared::Text | Compared::Key => {
                        text(a).zip(text(b)).map(|(a, b)| Seen::Texts(a, b))
                    }
                };
                // Of two long texts only the starts are known.
                let equal = matches!(&both, Some(Seen::Texts(a, b)) if a == b || a.cut && b.cut);
                seen.extend(both.filter(|_| !equal || *kind == Compared::Key));
            }
            let differed = seen.len() > before;
            let same = match kind {
                Compared::Text => !differed,
                Compared::Key => false,
                _ => runs > pairs,
            };
            let row = SITE | (nth as u32) << 1;
            ran.extend(differed.then_some(row));
            ran.extend(same.then_some(row | 1));
        }
        let mut first = HashSet::new();
        seen.retain(|s| first.insert(s.clone()));
        seen.truncate(MOST_SEEN);
        (ran, seen)
    }
}

/// Marks a comparison among [`Case::lines`].
const SITE: u32 = 1 << 31;

/// The `i64` at byte `at`.
fn word(bytes: &[u8], at: usize) -> u64 {
    let mut out = [0; 8];
    out.copy_from_slice(&bytes[at..at + 8]);
    u64::from_le_bytes(out)
}

/// The kept text `side`: its length and its first bytes.
fn text(side: &[u8]) -> Option<Text> {
    let (length, kept) = (word(side, 0) as usize, &side[8..]);
    let cut = length > kept.len();
    let kept = &kept[..length.min(kept.len())];
    let is = match std::str::from_utf8(kept) {
        // Its end is inside a character.
        Err(e) if cut => std::str::from_utf8(&kept[..e.valid_up_to()]).ok()?,
        all => all.ok()?,
    };
    Some(Text {
        is: is.to_string(),
        cut,
    })
}

/// A run of choices that made one part of a value: an element, or a value of the type `kind`.
#[derive(Clone)]
struct Part {
    kind: String,
    from: usize,
    to: usize,
}

/// The kind of a part whose removal leaves a shorter list.
const ITEM: &str = "item";

/// One case, and what it did.
pub(super) struct Case {
    choices: Vec<u64>,
    parts: Vec<Part>,
    /// Its values broke a rule or an assumption, so it says nothing.
    left_out: bool,
    /// The values as code, each after the line that asked for it.
    shown: Vec<(usize, String)>,
    /// How the test failed.
    pub(super) own: Option<String>,
    /// How a hook around it failed.
    pub(super) around: Option<String>,
    /// What it printed, to standard output and standard error.
    pub(super) printed: (Vec<u8>, String),
    /// The lines it ran, each with about how often, where the run counts them, and the
    /// comparisons ([`Sites::take`]).
    lines: Vec<u32>,
    /// The different sides of its comparisons.
    pub(super) seen: Vec<Seen>,
}

impl Case {
    /// The case `told`, the text of the module's `caseText`.
    pub(super) fn read(
        told: &str,
        own: Option<String>,
        around: Option<String>,
        printed: (Vec<u8>, String),
        lines: Vec<u32>,
    ) -> Result<Case, String> {
        let mut rows = told.lines();
        let left_out = rows.next() == Some("out");
        let bad = |what: &str| format!("the test's values give no {what}");
        let choices = numbers(rows.next().unwrap_or_default()).ok_or_else(|| bad("choices"))?;
        let words: Vec<&str> = (rows.next().unwrap_or_default()).split(' ').collect();
        let part = |w: &[&str]| match w {
            [kind, from, to] => Some(Part {
                kind: kind.to_string(),
                from: from.parse().ok()?,
                to: to.parse().ok()?,
            }),
            _ => None,
        };
        let parts = words.chunks_exact(3).map(part).collect::<Option<_>>();
        let shown = rows.filter_map(|r| {
            let (line, code) = r.split_once(' ')?;
            Some((line.parse().ok()?, code.to_string()))
        });
        Ok(Case {
            choices,
            parts: parts.ok_or_else(|| bad("parts"))?,
            left_out,
            shown: shown.collect(),
            own,
            around,
            printed,
            lines,
            seen: Vec::new(),
        })
    }

    /// The failure, where the case counts.
    fn failure(&self) -> Option<&str> {
        self.own.as_deref().filter(|_| !self.left_out)
    }

    /// Whether `self` is simpler than `other`: it has fewer choices, or smaller ones.
    fn simpler(&self, other: &Case) -> bool {
        let key = |c: &Case| (c.choices.len(), c.choices.clone());
        key(self) < key(other)
    }
}

/// The numbers of `text`, `None` if a word is none.
fn numbers(text: &str) -> Option<Vec<u64>> {
    text.split_whitespace().map(|w| w.parse().ok()).collect()
}

/// Where a test failed, by its message: the line it names, and without one its words with no
/// number and no quoted text. Two failures at one place are taken for one fault.
fn place(message: &str) -> String {
    let after = message.split_once(" line ").map_or("", |(_, rest)| rest);
    let line: String = after.chars().take_while(char::is_ascii_digit).collect();
    if !line.is_empty() {
        return line;
    }
    let first = message.lines().next().unwrap_or_default();
    let words = first.split('"').step_by(2);
    words
        .flat_map(str::chars)
        .filter(|c| !c.is_ascii_digit() && *c != '-')
        .collect()
}

/// A source of numbers (SplitMix64).
pub(super) struct Random(pub(super) u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let z = (self.0 ^ (self.0 >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        let z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// A number of any count of bits, most often a small one.
    fn number(&mut self) -> u64 {
        let most = [8, 8, 16, 64][self.below(4)];
        let bits = self.below(most + 1);
        self.next().checked_shr(64 - bits as u32).unwrap_or(0)
    }

    /// A number below `n`, and 0 for no `n`.
    pub(super) fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

/// How one test's values are hunted.
pub(super) struct Hunt<'a> {
    pub name: &'a str,
    pub cases: u32,
    /// Whether the test must fail to pass.
    pub fails: bool,
    pub seed: u64,
    /// The text of the test's file, whose line names a value.
    pub source: &'a str,
    /// How long to go on with cases that reach new code.
    pub fuzz: Option<Duration>,
    pub kept: &'a Kept,
}

/// How a hunt ended.
pub(super) enum Found {
    /// The test asked for no value: the one run it had.
    Plain(Case),
    /// Its result over all cases.
    Hunted(Hunted),
}

pub(super) struct Hunted {
    pub failure: Option<String>,
    pub printed: (Vec<u8>, String),
    pub runs: u32,
    /// What to say of a passed test.
    pub note: Option<String>,
}

type One<'a> = dyn FnMut(&Given) -> Result<Case, String> + 'a;

impl Hunt<'_> {
    /// Runs the test over its cases.
    pub(super) fn test(&self, one: &mut One) -> Result<Found, String> {
        // FNV-1a of the name, so every build of `vyrn` gives a test the same values.
        let mix = |h: u64, b: u8| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
        let named = self.name.bytes().fold(0xcbf2_9ce4_8422_2325, mix);
        let mut random = Random(named ^ self.seed);
        let mut runs = 0;
        let mut pool = Vec::new();
        for choices in self.kept.of(self.name) {
            runs += 1;
            let case = one(&repeat(&choices))?;
            if let Some(end) = self.ends(&case, runs, one)? {
                return Ok(Found::Hunted(end));
            }
            pool.push(case);
        }
        let (mut counted, mut left_out) = (0, 0);
        let mut printed = (Vec::new(), String::new());
        while counted < self.cases {
            runs += 1;
            let case = one(&Given {
                choices: &[],
                renewed: &[],
                swap: None,
                seed: Some(random.next()),
                size: i64::from(counted) * 100 / i64::from(self.cases.max(2) - 1),
                show: false,
            })?;
            if case.choices.is_empty() && runs == 1 {
                return Ok(Found::Plain(case));
            }
            if let Some(end) = self.ends(&case, runs, one)? {
                return Ok(Found::Hunted(end));
            }
            if case.left_out {
                left_out += 1;
                if left_out > self.cases.saturating_mul(LEFT_OUT) {
                    let why = format!(
                        "only {counted} of {runs} runs had values that meet the test's rules; \
                         write a function that builds such values"
                    );
                    return Ok(Found::Hunted(Hunted::failed(why, case.printed, runs)));
                }
                continue;
            }
            counted += 1;
            if counted == 1 {
                printed.clone_from(&case.printed);
            }
            if self.fuzz.is_some() {
                pool.push(case);
            }
        }
        let mut note = None;
        if let Some(time) = self.fuzz {
            let mut steered = Steered::new(pool);
            let until = Instant::now() + time;
            while Instant::now() < until {
                runs += 1;
                let Next {
                    choices,
                    renewed,
                    swap,
                } = steered.next(&mut random);
                let case = one(&Given {
                    choices: &choices,
                    renewed: &renewed,
                    swap: swap.as_ref(),
                    seed: Some(random.next()),
                    // Small values too: a run of them is short, so there are more.
                    size: [10, 30, 60, 100][random.below(4)],
                    show: false,
                })?;
                if let Some(mut end) = self.ends(&case, runs, one)? {
                    if let (Some(why), true) = (&mut end.failure, case.around.is_none()) {
                        *why += &format!("\n    kept in {}", self.kept.file.display());
                    }
                    return Ok(Found::Hunted(end));
                }
                steered.learn(case);
            }
            note = Some(format!(
                "{:?}: {runs} runs in {} s, {} of them reached new code",
                self.name,
                time.as_secs(),
                steered.pool.len()
            ));
        }
        let failure = self.fails.then(|| NEVER_FAILED.to_string());
        Ok(Found::Hunted(Hunted {
            failure,
            printed,
            runs,
            note,
        }))
    }

    /// The end of the hunt, where `case` is one.
    fn ends(&self, case: &Case, runs: u32, one: &mut One) -> Result<Option<Hunted>, String> {
        if let Some(why) = &case.around {
            let printed = case.printed.clone();
            return Ok(Some(Hunted::failed(why.clone(), printed, runs)));
        }
        let Some(why) = case.failure() else {
            return Ok(None);
        };
        if self.fails {
            return Ok(Some(Hunted {
                failure: None,
                printed: case.printed.clone(),
                runs,
                note: None,
            }));
        }
        let small = self.smallest(case, one)?;
        let choices = small.as_ref().map_or(&case.choices, |s| &s.choices);
        let last = one(&Given {
            show: true,
            ..repeat(choices)
        })?;
        let Some(why) = last.failure() else {
            let why = format!("{why}\n    the same values passed in another run");
            return Ok(Some(Hunted::failed(why, case.printed.clone(), runs)));
        };
        let value = |(line, code): &(usize, String)| {
            let name = self.source.lines().nth(line.saturating_sub(1));
            let name = name
                .and_then(bound)
                .map_or(String::new(), |n| format!("{n} = "));
            (*line, format!("{name}{code}"))
        };
        let values: Vec<(usize, String)> = last.shown.iter().map(value).collect();
        if self.fuzz.is_some() {
            self.kept.keep(self.name, choices, &values)?;
        }
        let mut why = why.to_string();
        for (line, value) in &values {
            why += &format!("\n    line {line}: {value}");
        }
        Ok(Some(Hunted::failed(why, last.printed, runs)))
    }

    /// The simplest case found that fails where `case` does; `None` if `case` does not fail
    /// again.
    fn smallest(&self, case: &Case, one: &mut One) -> Result<Option<Case>, String> {
        let site = place(case.failure().unwrap_or_default());
        let first = one(&repeat(&case.choices))?;
        if first.failure().map(place).as_ref() != Some(&site) {
            return Ok(None);
        }
        let mut s = Shrink {
            best: first,
            site,
            tried: HashSet::new(),
            left: SHRINKS,
            until: Instant::now() + SHRINK_TIME,
            one,
        };
        while s.round()? {}
        Ok(Some(s.best))
    }
}

/// Why a test that must fail did not pass.
pub(super) const NEVER_FAILED: &str = "it passed, and @Fails says it must not";

impl Hunted {
    fn failed(why: String, printed: (Vec<u8>, String), runs: u32) -> Hunted {
        Hunted {
            failure: Some(why),
            printed,
            runs,
            note: None,
        }
    }
}

/// The case of `choices` again.
fn repeat(choices: &[u64]) -> Given<'_> {
    Given {
        renewed: &[],
        swap: None,
        choices,
        seed: None,
        size: 100,
        show: false,
    }
}

/// The name that the first `let` of the source line `line` binds.
fn bound(line: &str) -> Option<&str> {
    let (_, rest) = line.split_once("let ")?;
    let rest = rest.trim_start();
    let rest = rest.strip_prefix("mut ").unwrap_or(rest).trim_start();
    let end = rest.find(|c: char| !c.is_alphanumeric() && c != '_')?;
    Some(&rest[..end]).filter(|n| !n.is_empty())
}

/// The search for the simplest case that fails as `best` does.
struct Shrink<'a, 'b> {
    best: Case,
    site: String,
    tried: HashSet<Vec<u64>>,
    left: u32,
    until: Instant,
    one: &'a mut One<'b>,
}

/// How many of the last comparisons of a case its values follow in the search for a simpler one.
const FOLLOWED: usize = 3;

/// The most choices of a case of which each may follow.
const FEW: usize = 6;

impl Shrink<'_, '_> {
    /// Whether the case of `choices` fails in the same place and is simpler. Then it is the best.
    fn better(&mut self, choices: Vec<u64>) -> Result<bool, String> {
        if self.left == 0 || choices == self.best.choices || !self.tried.insert(choices.clone()) {
            return Ok(false);
        }
        self.left = match Instant::now() < self.until {
            true => self.left - 1,
            false => 0,
        };
        let case = (self.one)(&repeat(&choices))?;
        let passed = case.own.is_none() && !case.left_out;
        if passed && !case.seen.is_empty() {
            return self.followed(&case);
        }
        Ok(self.took(case))
    }

    /// Takes `case` as the best, if it is.
    fn took(&mut self, case: Case) -> bool {
        let same = case.failure().is_some_and(|m| place(m) == self.site);
        let better = same && case.around.is_none() && case.simpler(&self.best);
        if better {
            self.best = case;
        }
        better
    }

    /// Whether `case`, which passes, fails again and is simpler once a value in it follows what
    /// the code compared it with last. A fault of two values that go together gets simpler only
    /// so: one of them alone never does.
    fn followed(&mut self, case: &Case) -> Result<bool, String> {
        // Each place of a few choices, for a value the code computes another from.
        let few = Some(case.choices.len()).filter(|n| *n <= FEW);
        for seen in case.seen.iter().rev().take(FOLLOWED) {
            for seen in [seen.clone(), seen.turned()]
                .into_iter()
                .filter(Seen::known)
            {
                for at in std::iter::once(None).chain((0..few.unwrap_or(0)).map(Some)) {
                    if self.left == 0 {
                        return Ok(false);
                    }
                    self.left -= 1;
                    let swap = Swap {
                        seen: seen.clone(),
                        at,
                    };
                    let next = (self.one)(&Given {
                        swap: Some(&swap),
                        ..repeat(&case.choices)
                    })?;
                    if self.took(next) {
                        return Ok(true);
                    }
                }
            }
        }
        Ok(false)
    }

    /// As [`Shrink::better`], with the choices from `from` to `to` replaced by `with`.
    fn without(&mut self, from: usize, to: usize, with: &[u64]) -> Result<bool, String> {
        let c = &self.best.choices;
        if from > to || to > c.len() {
            return Ok(false);
        }
        let all = [&c[..from], with, &c[to..]].concat();
        self.better(all)
    }

    /// Each way to a simpler case once; whether one helped.
    fn round(&mut self) -> Result<bool, String> {
        let mut any = self.elements()?;
        any |= self.plain()?;
        any |= self.values()?;
        any |= self.chunks()?;
        any |= self.numbers()?;
        any |= self.twins()?;
        any |= self.order()?;
        Ok(any && self.left > 0)
    }

    /// Removes elements of lists, first many at once.
    fn elements(&mut self) -> Result<bool, String> {
        let mut any = false;
        let halves = |n: &usize| (*n > 1).then(|| n / 2);
        for many in std::iter::successors(Some(self.items().len() / 2), halves) {
            let mut k = self.items().len();
            while k > 0 {
                k = k.min(self.items().len()).saturating_sub((many / 2).max(1));
                let items = self.items();
                let Some(&(mut from, to)) = items.get(k) else {
                    break;
                };
                // The elements before it in the same list, each ending where the next starts.
                for _ in 1..many {
                    match items.iter().find(|i| i.1 == from && i.0 < from) {
                        Some(before) => from = before.0,
                        None => break,
                    }
                }
                any |= self.without(from, to, &[])?;
            }
        }
        Ok(any)
    }

    /// Makes many choices 0 at once, so that a long list does not take a run for each. A 1 stays:
    /// it is most often that a list goes on.
    fn plain(&mut self) -> Result<bool, String> {
        let mut any = false;
        let mut many = self.best.choices.len();
        while many >= 8 {
            let mut from = 0;
            while from < self.best.choices.len() {
                let mut all = self.best.choices.clone();
                let to = all.len().min(from + many);
                (all[from..to].iter_mut().filter(|c| **c > 1)).for_each(|c| *c = 0);
                any |= self.better(all)?;
                from += many;
            }
            many /= 2;
        }
        Ok(any)
    }

    fn items(&self) -> Vec<(usize, usize)> {
        let items = self.best.parts.iter().filter(|p| p.kind == ITEM);
        items.map(|p| (p.from, p.to)).collect()
    }

    /// Puts a value's simplest form in its place, or a value inside it of the same type.
    fn values(&mut self) -> Result<bool, String> {
        let mut any = false;
        let mut k = self.best.parts.len();
        while k > 0 {
            k = k.min(self.best.parts.len()).saturating_sub(1);
            let Some(p) = self.best.parts.get(k).cloned() else {
                break;
            };
            let inner = self.best.parts.iter().filter(|q| {
                let inside = q.from >= p.from && q.to <= p.to && q.to - q.from < p.to - p.from;
                q.kind == p.kind && p.kind != ITEM && inside
            });
            let inner = inner.map(|q| self.best.choices[q.from..q.to].to_vec());
            let mut forms: Vec<Vec<u64>> = inner.collect();
            forms.sort_by_key(Vec::len);
            let zeros = (1..=3)
                .take_while(|n| *n < p.to - p.from)
                .map(|n| vec![0; n]);
            for form in zeros.chain(forms).collect::<Vec<_>>() {
                if self.without(p.from, p.to, &form)? {
                    any = true;
                    break;
                }
            }
        }
        Ok(any)
    }

    /// Removes choices that no part names.
    fn chunks(&mut self) -> Result<bool, String> {
        let mut any = false;
        for n in [8, 4, 2, 1] {
            let mut from = self.best.choices.len();
            while from > 0 {
                from = from.min(self.best.choices.len()).saturating_sub(1);
                any |= self.without(from, from + n, &[])?;
            }
        }
        Ok(any)
    }

    /// Makes each choice as small as it gets.
    fn numbers(&mut self) -> Result<bool, String> {
        let mut any = false;
        let mut k = 0;
        while k < self.best.choices.len() {
            any |= self.least(&[k])?;
            k += 1;
        }
        Ok(any)
    }

    /// Makes equal choices smaller together, for a fault that needs two equal values.
    fn twins(&mut self) -> Result<bool, String> {
        let mut places: BTreeMap<u64, Vec<usize>> = BTreeMap::new();
        for (k, c) in self.best.choices.iter().enumerate().filter(|c| *c.1 > 0) {
            places.entry(*c).or_default().push(k);
        }
        let mut any = false;
        for at in places.into_values().filter(|at| at.len() > 1) {
            any |= self.least(&at)?;
            // Of many, two may be enough. The rest of them mean something else.
            for (k, a) in at
                .iter()
                .enumerate()
                .filter(|_| (3..12).contains(&at.len()))
            {
                for b in &at[k + 1..] {
                    let c = &self.best.choices;
                    if c.get(*a) == c.get(*b) {
                        any |= self.least(&[*a, *b])?;
                    }
                }
            }
        }
        Ok(any)
    }

    /// Puts the simpler one of two like neighbours first.
    fn order(&mut self) -> Result<bool, String> {
        let mut any = false;
        for p in self.best.parts.clone() {
            let beside = |q: &&Part| q.from == p.to && q.kind == p.kind;
            let Some(q) = self.best.parts.iter().find(beside).cloned() else {
                continue;
            };
            let c = &self.best.choices;
            let (Some(first), Some(second)) = (c.get(p.from..p.to), c.get(q.from..q.to)) else {
                continue;
            };
            let swapped = [second, first].concat();
            any |= self.without(p.from, q.to, &swapped)?;
        }
        Ok(any)
    }

    /// Makes the choices at `at`, which are equal, as small as they get. A number's sign is its
    /// choice's last bit, so the search goes by steps of 2 first.
    fn least(&mut self, at: &[usize]) -> Result<bool, String> {
        let now = |s: &Self| at.first().and_then(|k| s.best.choices.get(*k)).copied();
        let Some(start) = now(self).filter(|c| *c > 0) else {
            return Ok(false);
        };
        let set = |s: &mut Self, to: u64| {
            let mut c = s.best.choices.clone();
            for k in at {
                match c.get_mut(*k) {
                    Some(x) => *x = to,
                    None => return Ok(false),
                }
            }
            s.better(c)
        };
        if set(self, 0)? {
            return Ok(true);
        }
        for step in [2, 1] {
            // `low` steps down still fail as the best does; `high` steps do not.
            let Some(from) = now(self) else {
                break;
            };
            let (mut low, mut high) = (0, from / step + 1);
            while high - low > 1 {
                let middle = low + (high - low) / 2;
                match set(self, from - middle * step)? {
                    true => low = middle,
                    false => high = middle,
                }
            }
        }
        Ok(now(self).is_some_and(|c| c < start))
    }
}

/// The cases that reached new code, which the next ones are made from.
struct Steered {
    pool: Vec<Case>,
    seen: HashSet<u32>,
    /// The place in `pool` of the case that ran these lines.
    by: HashMap<Vec<u32>, usize>,
    /// The changes to try that the comparisons of a kept case ask for, with its place in `pool`.
    asked: VecDeque<(usize, Swap)>,
    /// The case before, where it was not kept. Two values that go together often take two
    /// steps: a change of the one reaches nothing new, and then the other follows it.
    last: Option<Case>,
}

/// What the next case starts from: see [`Given`].
#[derive(Default)]
struct Next {
    choices: Vec<u64>,
    renewed: Vec<usize>,
    swap: Option<Swap>,
}

impl Steered {
    fn new(cases: Vec<Case>) -> Steered {
        let mut s = Steered {
            pool: Vec::new(),
            seen: HashSet::new(),
            by: HashMap::new(),
            asked: VecDeque::new(),
            last: None,
        };
        cases.into_iter().for_each(|c| s.learn(c));
        s
    }

    /// Keeps `case` if it ran a line no case ran before, or ran one far more often. A simpler
    /// case takes the place of a kept one that ran the same lines: fewer choices leave fewer to
    /// change in vain.
    fn learn(&mut self, case: Case) {
        self.last = None;
        if case.left_out {
            return;
        }
        let before = self.seen.len();
        self.seen.extend(&case.lines);
        if self.seen.len() > before {
            let at = self.pool.len();
            self.by.insert(case.lines.clone(), at);
            let ways = case.seen.iter().flat_map(|s| [s.clone(), s.turned()]);
            let ways = ways.filter(Seen::known);
            let ways = ways.filter(|s| *s != s.turned());
            (self.asked).extend(ways.map(|seen| (at, Swap { seen, at: None })));
            self.pool.push(case);
        } else if let Some(at) = self.by.get(&case.lines) {
            if case.simpler(&self.pool[*at]) {
                self.pool[*at] = case;
            } else {
                self.last = Some(case);
            }
        } else {
            self.last = Some(case);
        }
    }

    /// What to try next: the choices of a kept case, changed in a few places, places to choose
    /// anew, or a value to change to what it was compared with. Nothing at times, for a new case.
    fn next(&mut self, random: &mut Random) -> Next {
        if self.pool.is_empty() || random.below(10) == 0 {
            return Next::default();
        }
        if random.below(2) == 0 {
            if let Some((at, swap)) = self.asked.pop_front() {
                return Next {
                    choices: self.pool[at].choices.clone(),
                    swap: Some(swap),
                    ..Next::default()
                };
            }
        }
        // The newest ones half of the time: they are the least tried.
        let newest = match random.below(2) {
            0 => self.pool.len().min(8),
            _ => self.pool.len(),
        };
        let at = self.pool.len() - 1 - random.below(newest);
        let last = self.last.as_ref().filter(|c| !c.seen.is_empty());
        let (case, learns) = match last.filter(|_| random.below(3) == 0) {
            Some(last) => (last, true),
            None => (&self.pool[at], random.below(4) == 0),
        };
        let mut out = case.choices.clone();
        // A value the code computes from another is found by the place of its choice: the number
        // there changes by as much as the two sides differ.
        if !case.seen.is_empty() && learns {
            // The last ones half of the time: the code got no further than those.
            let last = match random.below(2) {
                0 => case.seen.len().min(2),
                _ => case.seen.len(),
            };
            let mut seen = case.seen[case.seen.len() - 1 - random.below(last)].clone();
            if random.below(2) == 0 || !seen.known() {
                seen = seen.turned();
            }
            if random.below(3) == 0 {
                seen = seen.beside(random.below(2) == 0);
            }
            // Long arrays and texts take most of the places, and code compares the others: a
            // place near the start as often as any.
            let near = match random.below(2) {
                0 => out.len(),
                _ => out.len().min(2 << random.below(5)),
            };
            let at = (random.below(3) > 0 || seen == seen.turned()).then(|| random.below(near));
            return Next {
                choices: out,
                swap: Some(Swap { seen, at }),
                ..Next::default()
            };
        }
        // Half of the cases change only by values that the module chooses: among those are the
        // ones that code often forgets.
        if random.below(2) == 0 {
            let places = 0..1 + random.below(3);
            let renewed = places.map(|_| random.below(out.len())).collect();
            return Next {
                choices: out,
                renewed,
                ..Next::default()
            };
        }
        for nth in 0..1 << random.below(4) {
            // The parts hold for the choices as the case made them.
            let part = match nth {
                0 if !case.parts.is_empty() => Some(&case.parts[random.below(case.parts.len())]),
                _ => None,
            };
            self.change(&mut out, part, random);
        }
        Next {
            choices: out,
            ..Next::default()
        }
    }

    fn change(&self, out: &mut Vec<u64>, part: Option<&Part>, random: &mut Random) {
        let at = random.below(out.len());
        match (random.below(10), part) {
            (0, Some(p)) => drop(out.drain(p.from..p.to)),
            (1, Some(p)) => {
                let again = out[p.from..p.to].to_vec();
                out.splice(p.to..p.to, again);
            }
            (2 | 3, Some(p)) => {
                let other = &self.pool[random.below(self.pool.len())];
                let same: Vec<&Part> = other.parts.iter().filter(|q| q.kind == p.kind).collect();
                if let Some(q) = same.get(random.below(same.len())) {
                    out.splice(p.from..p.to, other.choices[q.from..q.to].iter().copied());
                }
            }
            (4, _) => out.truncate(at),
            (5, _) => {
                let n = random.number();
                out.insert(at, n);
            }
            // Code compares two parts of a value at times: one choice as another, and equal
            // choices changed together.
            (6, _) => {
                let from = random.below(out.len());
                if let Some(c) = out.get(from).copied() {
                    out[at] = c;
                }
            }
            (7, _) => {
                if let Some(c) = out.get(at).copied() {
                    let to = random.number();
                    out.iter_mut().filter(|x| **x == c).for_each(|x| *x = to);
                }
            }
            (8, _) => {
                if let Some(c) = out.get_mut(at) {
                    *c = random.number();
                }
            }
            _ => {
                if let Some(c) = out.get_mut(at) {
                    let by = 1 + random.below(4) as u64;
                    *c = match random.below(2) {
                        0 => c.wrapping_add(by),
                        _ => c.saturating_sub(by),
                    };
                }
            }
        }
    }
}

/// How often each line that `own` names ran, as [`Case::lines`] holds it: the line's place and
/// the power of two its count reached. `before` is what the counters held before the case, and
/// then what they hold now.
pub(super) fn ran(before: &mut Vec<u64>, now: Vec<u64>, own: &[bool]) -> Vec<u32> {
    let old = std::mem::replace(before, now);
    let times = |(k, n): (usize, &u64)| {
        let times = n - old.get(k).unwrap_or(&0);
        let is = times > 0 && own.get(k) == Some(&true);
        is.then(|| (k as u32) << 4 | times.ilog2().min(15))
    };
    before.iter().enumerate().filter_map(times).collect()
}

/// The failing cases that `--fuzz` kept for one test file, which each `vyrn test` repeats:
/// `cases/<file's stem>.txt` beside it. A line `test <name>` starts a test, and each line of
/// choices after it is a case. The lines from `#` on before a case say its values.
pub(super) struct Kept {
    file: PathBuf,
}

impl Kept {
    pub(super) fn of_file(path: &str) -> Kept {
        let stem = Path::new(path).with_extension("txt");
        let name = stem.file_name().unwrap_or_default();
        Kept {
            file: stem.with_file_name("cases").join(name),
        }
    }

    fn text(&self) -> String {
        std::fs::read_to_string(&self.file).unwrap_or_default()
    }

    fn of(&self, test: &str) -> Vec<Vec<u64>> {
        let text = self.text();
        let mut inside = false;
        let mut out = Vec::new();
        for line in text.lines() {
            match line.strip_prefix("test ") {
                Some(name) => inside = name == format!("{test:?}"),
                None if inside => out.extend(numbers(line).filter(|c| !c.is_empty())),
                None => {}
            }
        }
        out
    }

    fn keep(&self, test: &str, choices: &[u64], values: &[(usize, String)]) -> Result<(), String> {
        if self.of(test).iter().any(|c| c == choices) {
            return Ok(());
        }
        let words: Vec<String> = choices.iter().map(u64::to_string).collect();
        let head = format!("test {test:?}\n");
        let values: String = values.iter().map(|(_, v)| format!("# {v}\n")).collect();
        let case = format!("{values}{}\n", words.join(" "));
        let mut text = self.text();
        match text.find(&head) {
            Some(at) => text.insert_str(at + head.len(), &case),
            None => text += &format!("{head}{case}"),
        }
        let dir = self.file.parent().unwrap_or(Path::new("."));
        (std::fs::create_dir_all(dir).and_then(|()| std::fs::write(&self.file, text)))
            .map_err(|e| format!("cannot write {}: {e}", self.file.display()))
    }
}

/// Tells the module the numbers and texts of `sources`, which its values take at times: where
/// a program compares with one, few other values reach the code behind it.
pub(super) fn words(sources: &[String], res: &mut Resident) -> Result<(), String> {
    let mut numbers = std::collections::BTreeSet::new();
    let mut floats = std::collections::BTreeSet::new();
    let mut texts = std::collections::BTreeSet::new();
    let tokens = |s: &String| vyrn_frontend::lexer::lex(s).unwrap_or_default();
    for t in sources.iter().flat_map(tokens) {
        match t.tok {
            // A value is a smaller number often enough without it.
            Tok::Int(n) if n.unsigned_abs() >= 16 => drop(numbers.insert(n)),
            Tok::Float(x) => drop(floats.insert(x.to_bits())),
            Tok::Byte(b) => drop(numbers.insert(b.into())),
            Tok::Str(s) => drop(texts.insert(s)),
            Tok::TemplateStr { parts, .. } => texts.extend(parts),
            _ => {}
        }
    }
    for n in numbers {
        res.order(CASE_WORD, &[n, 0])?;
    }
    for bits in floats {
        res.order(CASE_WORD, &[bits as i64, 2])?;
    }
    for s in texts.iter().filter(|s| !s.is_empty() && s.len() <= 64) {
        res.order(CASE_WORD, &[-1, 1])?;
        for c in s.chars() {
            res.order(CASE_WORD, &[i64::from(u32::from(c)), 1])?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A module whose test takes up to three numbers and fails where `fails` holds.
    fn run(fails: fn(&[u64]) -> bool) -> impl FnMut(&Given) -> Result<Case, String> {
        move |g: &Given| {
            let mut random = g.seed.map(Random);
            let mut next = |k: usize| {
                let drawn = random.as_mut().map_or(0, |r| r.next() % 1000);
                g.choices.get(k).copied().unwrap_or(drawn)
            };
            let choices: Vec<u64> = (0..3).map(&mut next).collect();
            let why = fails(&choices).then(|| "assertion failed at line 7: no".to_string());
            Case::read(
                &format!(
                    "in\n{} {} {}\n\n7 {choices:?}",
                    choices[0], choices[1], choices[2]
                ),
                why,
                None,
                Default::default(),
                Vec::new(),
            )
        }
    }

    fn hunted(fails: fn(&[u64]) -> bool, must: bool) -> Option<String> {
        let hunt = Hunt {
            name: "t",
            cases: CASES,
            fails: must,
            seed: 0,
            source: "",
            fuzz: None,
            kept: &Kept::of_file("no/such.vyrn"),
        };
        match hunt.test(&mut run(fails)) {
            Ok(Found::Hunted(h)) => h.failure,
            _ => Some("no result".to_string()),
        }
    }

    #[test]
    fn a_failure_shrinks_to_the_smallest_choices() {
        let why = hunted(|c| c[1] > 500, false);
        assert!(why.is_some_and(|w| w.ends_with("line 7: [0, 501, 0]")));
        let why = hunted(|c| c[0] > 300 && c[2] % 2 == 1, false);
        assert!(why.is_some_and(|w| w.ends_with("line 7: [301, 0, 1]")));
    }

    #[test]
    fn a_test_that_must_fail_passes_by_one_case() {
        assert_eq!(hunted(|c| c[1] > 500, true), None);
        assert_eq!(hunted(|_| false, true).as_deref(), Some(NEVER_FAILED));
    }

    #[test]
    fn two_failures_at_one_place_are_one() {
        assert_eq!(place("assertion failed at line 12: 1 != 2"), "12");
        let out = |n: u32| format!("array index {n} out of bounds");
        assert_eq!(place(&out(3)), place(&out(14)));
        assert_ne!(place(&out(3)), place("division by zero"));
    }

    #[test]
    fn a_line_names_what_it_binds() {
        assert_eq!(bound("    let order = anyValue<Order>()"), Some("order"));
        assert_eq!(bound("  let mut xs: Array<Int64> = anyValue()"), Some("xs"));
        assert_eq!(bound("  let (a, b) = anyValue()"), None);
        assert_eq!(bound("  check(anyValue())"), None);
    }
}
