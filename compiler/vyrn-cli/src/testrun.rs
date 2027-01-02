//! `vyrn test`, and the bodies of `vyrn bench --check`: which blocks run, in what
//! order, and what a reporter says of each.
//!
//! One file runs in this process. A project, a directory or several files run as
//! one child `vyrn test` per file, so files run at the same time and share no
//! state; each child hands its results back as the `json` reporter's document.

use super::cases::{self, Case as Drawn, Given};
use super::coverage::Coverage;
use super::*;
use std::fmt::Write as _;
use std::time::{Duration, Instant};
use vyrn_frontend::ast::NamedBlock;
use vyrn_frontend::bodies::{door, plan_door, Doors, FLUSH_DOOR};
use vyrn_frontend::loader::{CASE_BEGIN, CASE_TEXT};
use vyrn_frontend::mock::UNMOCK;
use vyrn_frontend::schema::{parse_json, Json};

/// What became of one block.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Status {
    Passed,
    Failed,
    Skipped,
    Todo,
}

/// Each [`Status`]: its word in a report, and its letter under `dots`.
const STATUSES: &[(Status, &str, char)] = &[
    (Status::Passed, "passed", '.'),
    (Status::Failed, "failed", 'F'),
    (Status::Skipped, "skipped", 's'),
    (Status::Todo, "todo", 't'),
];

impl Status {
    fn row(self) -> &'static (Status, &'static str, char) {
        (STATUSES.iter().find(|s| s.0 == self)).expect("every status has a row")
    }
}

/// One line of a report: a test, or a hook that failed.
struct Case {
    /// `test`, `bench`, or the hook's phase.
    kind: String,
    name: String,
    line: usize,
    status: Status,
    /// Why it failed or was skipped.
    message: String,
    /// How many times it ran.
    runs: u32,
    millis: f64,
}

/// What one file's blocks came to.
#[derive(Default)]
struct FileRun {
    file: String,
    /// Set where the file never ran: it does not load, or its child died.
    broken: Option<String>,
    cases: Vec<Case>,
    /// The tests an `@Only` beside them left out.
    left_out: usize,
    /// What became of its snapshots, a line each.
    notes: Vec<String>,
    /// What its tests ran, where the command line asks ([`Asked::covers`]).
    coverage: Coverage,
}

impl FileRun {
    fn count(&self, status: Status) -> usize {
        self.cases.iter().filter(|c| c.status == status).count()
    }

    fn ok(&self) -> bool {
        self.broken.is_none() && self.count(Status::Failed) == 0
    }

    /// `2 passed, 0 failed`, then each count that is not 0.
    fn footer(&self, passed: &str) -> String {
        let mut out = format!(
            "{} {passed}, {} failed",
            self.count(Status::Passed),
            self.count(Status::Failed)
        );
        for (status, word, _) in &STATUSES[2..] {
            match self.count(*status) {
                0 => {}
                n => out.push_str(&format!(", {n} {word}")),
            }
        }
        if self.left_out > 0 {
            out.push_str(&format!(", {} left out by @Only", self.left_out));
        }
        out
    }
}

/// How a run is told. A reporter that writes a line per test prints while the run
/// goes; one that writes a document writes it once, over every file.
struct Reporter {
    name: &'static str,
    /// What to print of a test once it ended.
    each: fn(&Case) -> String,
    /// What to print after a file's last test, before the counts; `None` for a
    /// reporter that writes a document.
    end: Option<fn(&FileRun) -> String>,
    whole: fn(&[FileRun]) -> String,
}

const NO_CASE: fn(&Case) -> String = |_| String::new();
const NO_WHOLE: fn(&[FileRun]) -> String = |_| String::new();

const REPORTERS: &[Reporter] = &[
    Reporter {
        name: "list",
        each: |c| format!("{}\n", told(c)),
        end: Some(|_| "\n".to_string()),
        whole: NO_WHOLE,
    },
    Reporter {
        name: "failures",
        each: |c| match c.status {
            Status::Failed => format!("{}\n", told(c)),
            _ => String::new(),
        },
        end: Some(|_| String::new()),
        whole: NO_WHOLE,
    },
    Reporter {
        name: "dots",
        each: |c| c.status.row().2.to_string(),
        end: Some(|r| {
            let failed = r.cases.iter().filter(|c| c.status == Status::Failed);
            let lines: String = failed.map(|c| format!("{}\n", told(c))).collect();
            format!("\n{lines}")
        }),
        whole: NO_WHOLE,
    },
    Reporter {
        name: "json",
        each: NO_CASE,
        end: None,
        whole: json,
    },
    Reporter {
        name: "junit",
        each: NO_CASE,
        end: None,
        whole: junit,
    },
    Reporter {
        name: "github",
        each: NO_CASE,
        end: None,
        whole: github,
    },
    Reporter {
        name: LCOV,
        each: NO_CASE,
        end: None,
        whole: |runs| runs.iter().map(|r| r.coverage.lcov()).collect(),
    },
];

/// The reporter of what the tests ran, which makes the run count it.
const LCOV: &str = "lcov";

/// The reporter a run without `--reporter` prints by.
const DEFAULT: &str = "list";

/// `test "name" ... ok`, as `list` prints it.
fn told(c: &Case) -> String {
    let what = match c.status {
        Status::Passed if c.runs > 1 => format!("ok ({} runs)", c.runs),
        Status::Passed => "ok".to_string(),
        Status::Failed if c.runs > 1 => format!("FAILED: {} ({} runs)", c.message, c.runs),
        Status::Failed => format!("FAILED: {}", c.message),
        Status::Skipped => format!("skipped: {}", c.message),
        Status::Todo => "todo".to_string(),
    };
    format!("{} {:?} ... {what}", c.kind, c.name)
}

fn json(runs: &[FileRun]) -> String {
    let files = runs.iter().map(|r| {
        let cases = r.cases.iter().map(|c| {
            Json::Obj(vec![
                ("kind".into(), Json::Str(c.kind.clone())),
                ("name".into(), Json::Str(c.name.clone())),
                ("line".into(), Json::Num(c.line as f64)),
                ("status".into(), Json::Str(c.status.row().1.into())),
                ("message".into(), Json::Str(c.message.clone())),
                ("runs".into(), Json::Num(c.runs.into())),
                ("ms".into(), Json::Num(c.millis)),
            ])
        });
        Json::Obj(vec![
            ("file".into(), Json::Str(r.file.clone())),
            (
                "error".into(),
                r.broken.clone().map_or(Json::Null, Json::Str),
            ),
            ("leftOut".into(), Json::Num(r.left_out as f64)),
            ("tests".into(), Json::Arr(cases.collect())),
        ])
    });
    let doc = Json::Obj(vec![("files".into(), Json::Arr(files.collect()))]);
    format!("{}\n", json_pretty(&doc, 0))
}

/// Reads [`json`]'s document of one file back; `None` where it is none.
fn read_json(text: &str) -> Option<FileRun> {
    let doc = parse_json(text).ok()?;
    let Json::Arr(files) = doc.get("files")? else {
        return None;
    };
    let f = files.first()?;
    let num = |j: &Json, k: &str| match j.get(k) {
        Some(Json::Num(n)) => Some(*n),
        _ => None,
    };
    let text = |j: &Json, k: &str| Some(j.get(k)?.as_str()?.to_string());
    let Json::Arr(tests) = f.get("tests")? else {
        return None;
    };
    let cases = tests.iter().map(|t| {
        let word = text(t, "status")?;
        Some(Case {
            kind: text(t, "kind")?,
            name: text(t, "name")?,
            line: num(t, "line")? as usize,
            status: STATUSES.iter().find(|s| s.1 == word)?.0,
            message: text(t, "message")?,
            runs: num(t, "runs")? as u32,
            millis: num(t, "ms")?,
        })
    });
    Some(FileRun {
        file: text(f, "file")?,
        broken: text(f, "error"),
        cases: cases.collect::<Option<_>>()?,
        left_out: num(f, "leftOut")? as usize,
        // The child printed them.
        notes: Vec::new(),
        coverage: Coverage::default(),
    })
}

/// `s` as XML text or an attribute's value. XML 1.0 cannot hold most control
/// characters, so each becomes U+FFFD.
fn xml(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\n' => out.push_str("&#10;"),
            '\t' => out.push_str("&#9;"),
            '\0'..='\x1f' | '\u{fffe}' | '\u{ffff}' => out.push('\u{fffd}'),
            c => out.push(c),
        }
    }
    out
}

/// The JUnit XML that CI services read: a suite per file, a case per test.
fn junit(runs: &[FileRun]) -> String {
    let secs = |ms: f64| ms / 1000.0;
    let mut out = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<testsuites>\n");
    for r in runs {
        let time: f64 = r.cases.iter().map(|c| c.millis).sum();
        let _ = writeln!(
            out,
            "  <testsuite name=\"{}\" tests=\"{}\" failures=\"{}\" errors=\"{}\" skipped=\"{}\" time=\"{:.3}\">",
            xml(&r.file),
            r.cases.len(),
            r.count(Status::Failed),
            usize::from(r.broken.is_some()),
            r.count(Status::Skipped) + r.count(Status::Todo),
            secs(time),
        );
        if let Some(why) = &r.broken {
            let _ = writeln!(
                out,
                "    <testcase name=\"load\" classname=\"{}\"><error message=\"{}\"/></testcase>",
                xml(&r.file),
                xml(why)
            );
        }
        for c in &r.cases {
            let inner = match c.status {
                Status::Passed => String::new(),
                Status::Failed => format!("<failure message=\"{}\"/>", xml(&c.message)),
                Status::Skipped => format!("<skipped message=\"{}\"/>", xml(&c.message)),
                Status::Todo => "<skipped message=\"todo\"/>".to_string(),
            };
            let _ = writeln!(
                out,
                "    <testcase name=\"{}\" classname=\"{}\" file=\"{}\" line=\"{}\" time=\"{:.3}\">{inner}</testcase>",
                xml(&c.name),
                xml(&r.file),
                xml(&r.file),
                c.line,
                secs(c.millis),
            );
        }
        out.push_str("  </testsuite>\n");
    }
    out.push_str("</testsuites>\n");
    out
}

/// GitHub Actions' workflow commands: each failure is an annotation on its test's line.
fn github(runs: &[FileRun]) -> String {
    let data = |s: &str| {
        s.replace('%', "%25")
            .replace('\r', "%0D")
            .replace('\n', "%0A")
    };
    let prop = |s: &str| data(s).replace(':', "%3A").replace(',', "%2C");
    let mut out = String::new();
    for r in runs {
        if let Some(why) = &r.broken {
            let _ = writeln!(out, "::error file={}::{}", prop(&r.file), data(why));
        }
        for c in r.cases.iter().filter(|c| c.status == Status::Failed) {
            let _ = writeln!(
                out,
                "::error file={},line={},title={}::{}",
                prop(&r.file),
                c.line,
                prop(&c.name),
                data(&c.message)
            );
        }
    }
    out
}

/// A command line's `--reporter`s: the one that prints as the run goes, and each
/// document with where it goes, standard output where `None`.
struct Told {
    live: Option<&'static Reporter>,
    documents: Vec<(&'static Reporter, Option<String>)>,
}

impl Told {
    /// # Errors
    ///
    /// An unknown reporter, a second one that prints as the run goes, or a file for
    /// one: printed with the usage line, exit 2.
    fn of(call: &Call) -> Result<Told, ExitCode> {
        let mut told = Told {
            live: None,
            documents: Vec::new(),
        };
        let given = call.given.iter().filter(|g| g.0 == "--reporter");
        for spec in given.filter_map(|g| g.1.as_deref()) {
            let (name, file) = match spec.split_once('=') {
                Some((name, file)) => (name, Some(file.to_string())),
                None => (spec, None),
            };
            let Some(r) = REPORTERS.iter().find(|r| r.name == name) else {
                let names: Vec<&str> = REPORTERS.iter().map(|r| r.name).collect();
                let names = names.join(", ");
                return Err(call.refuse(&format!(
                    "no reporter `{name}`: --reporter takes one of {names}"
                )));
            };
            match (r.end.is_some(), file) {
                (false, file) => told.documents.push((r, file)),
                (true, Some(_)) => {
                    return Err(
                        call.refuse(&format!("the reporter `{name}` prints and takes no file"))
                    )
                }
                (true, None) if told.live.is_some() => {
                    return Err(call.refuse("two reporters print as the tests run: keep one"))
                }
                (true, None) => told.live = Some(r),
            }
        }
        // A document on standard output is the whole of it.
        if told.live.is_none() && told.documents.iter().all(|d| d.1.is_some()) {
            told.live = REPORTERS.iter().find(|r| r.name == DEFAULT);
        }
        Ok(told)
    }

    /// Writes each document. Returns whether every one was written.
    fn write(&self, runs: &[FileRun]) -> bool {
        let mut ok = true;
        for (r, file) in &self.documents {
            let text = (r.whole)(runs);
            let Some(file) = file else {
                print!("{text}");
                continue;
            };
            if let Err(e) = std::fs::write(file, text) {
                eprintln!("error: cannot write {file}: {e}");
                ok = false;
            }
        }
        ok
    }
}

/// What the command line asks of every file's run.
struct Asked {
    name: Option<String>,
    /// Stop after this many failures.
    bail: usize,
    /// Shuffles the tests of a file, and says so.
    seed: Option<u64>,
    /// The limit of a run with no `@Timeout`.
    timeout: Option<u64>,
    /// How long to go on with each test that asks for values.
    fuzz: Option<Duration>,
    /// Keeps each snapshot that differs, and removes those no test reads.
    update: bool,
    /// Whether to print what the tests ran.
    coverage: bool,
    /// The percent of the lines that must have run.
    least: Option<f64>,
    told: Told,
}

impl Asked {
    /// Whether the run counts lines.
    fn covers(&self) -> bool {
        self.coverage || self.told.documents.iter().any(|d| d.0.name == LCOV)
    }

    /// Prints `all` where asked, and returns whether enough of it ran.
    fn covered(&self, all: &Coverage) -> bool {
        if self.coverage && self.told.live.is_some() {
            print!("\n{}", all.table());
        }
        let short = self.least.filter(|least| all.percent() < *least);
        if let Some(least) = short {
            let ran = all.percent();
            eprintln!("coverage: {ran:.1}% of the lines ran, under --min-coverage {least}");
        }
        short.is_none()
    }

    fn of(call: &Call) -> Result<Asked, ExitCode> {
        let positive = |flag| match call.parsed::<u64>(flag, "a positive number")? {
            Some(0) => Err(call.refuse(&format!("{flag} needs a positive number"))),
            n => Ok(n),
        };
        let seed = match (call.parsed("--seed", "a number")?, call.has("--shuffle")) {
            (None, true) => {
                let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
                Some(now.map_or(0, |d| u64::from(d.subsec_nanos())))
            }
            (seed, _) => seed,
        };
        let least: Option<f64> = call.parsed("--min-coverage", "a percentage")?;
        if least.is_some_and(|p| !(0.0..=100.0).contains(&p)) {
            return Err(call.refuse("--min-coverage needs a percentage from 0 to 100"));
        }
        Ok(Asked {
            name: call.value("--name").map(str::to_string),
            bail: positive("--bail")?.map_or(usize::MAX, |n| n as usize),
            seed,
            timeout: positive("--timeout")?,
            fuzz: positive("--fuzz")?.map(Duration::from_secs),
            update: call.has("--update"),
            coverage: call.has("--coverage") || least.is_some(),
            least,
            told: Told::of(call)?,
        })
    }
}

/// Puts `xs` in an order that `seed` alone decides (Fisher and Yates' shuffle).
fn shuffle<T>(xs: &mut [T], seed: u64) {
    let mut random = cases::Random(seed);
    for i in (1..xs.len()).rev() {
        xs.swap(i, random.below(i + 1));
    }
}

/// `vyrn test [file or directory ...]`: runs the `test` blocks of one file, or of
/// each file of a project, a directory or a list ([`many`]). Exits 1 if any failed.
/// A file with no tests prints `no tests` and exits 0.
pub(super) fn test_cmd(call: &Call) -> Outcome {
    let asked = Asked::of(call)?;
    // A test ends within milliseconds, and proving checks away takes longer than
    // running them. A measured run describes what a build ships.
    if call.flags.profile.is_none() {
        vyrn_lower::check::keep();
    }
    let project = match call.pos.is_empty() {
        true => Project::of(None, call.flags.clone())?
            .manifest
            .map(|m| m.dir),
        false => None,
    };
    let files = match (&call.pos[..], project) {
        ([], Some(dir)) => vec![dir],
        ([one], _) if !Path::new(one).is_dir() => return one_file(call, &asked, one),
        ([], None) => return Err(call.refuse("no input file, and no vyrn.json found")),
        (paths, _) => paths.to_vec(),
    };
    many(call, &asked, &files)
}

fn one_file(call: &Call, asked: &Asked, path: &str) -> Outcome {
    wasmrun::warm();
    let p = Project::of(Some(path), call.flags.clone())?;
    let source = read_source(path)?;
    let doors = Doors {
        bench: false,
        named: asked.name.clone(),
    };
    let loaded = p.opened(path, &source, &doors)?;
    let stamp = || measured::stamp(&source, &loaded.0.module_hashes);
    let profile = call.flags.profile.map(|how| (how, stamp()));
    let run = match doors.of(&loaded.0).is_empty() {
        true => FileRun {
            file: path.to_string(),
            ..FileRun::default()
        },
        false => run_bodies(&p, path, loaded, "test", &doors, profile, asked)?,
    };
    if let Some(live) = asked.told.live {
        match run.cases.is_empty() && run.left_out == 0 {
            true => println!("no tests"),
            false => ended(live, &run, "passed", asked.seed),
        }
    }
    let enough = asked.covered(&run.coverage);
    Ok(
        match asked.told.write(std::slice::from_ref(&run)) && run.ok() && enough {
            true => ExitCode::SUCCESS,
            false => ExitCode::FAILURE,
        },
    )
}

/// Prints what follows a file's last test.
fn ended(live: &Reporter, run: &FileRun, passed: &str, seed: Option<u64>) {
    let end = live.end.map_or(String::new(), |end| end(run));
    println!("{end}{}", run.footer(passed));
    run.notes.iter().for_each(|n| println!("{n}"));
    if let Some(seed) = seed {
        println!("shuffled: --seed {seed} repeats this order");
    }
}

/// `vyrn bench --check`: runs each block of `loaded` that `doors` opens once.
pub(super) fn check_benches(p: &Project, path: &str, loaded: Loaded, doors: &Doors) -> Outcome {
    let live = REPORTERS.iter().find(|r| r.name == DEFAULT);
    let asked = Asked {
        name: None,
        bail: usize::MAX,
        seed: None,
        timeout: None,
        fuzz: None,
        update: false,
        coverage: false,
        least: None,
        told: Told {
            live,
            documents: Vec::new(),
        },
    };
    let run = run_bodies(p, path, loaded, "bench", doors, None, &asked)?;
    if let Some(live) = live {
        ended(live, &run, "ok", None);
    }
    Ok(match run.ok() {
        true => ExitCode::SUCCESS,
        false => ExitCode::FAILURE,
    })
}

/// The snapshots of one test file (`std/test/snapshot`), which a run reads through its
/// environment.
struct Snapshots {
    /// `snapshots/<file's stem>` beside the file, from the working directory: a guest
    /// reaches no file above that.
    dir: String,
    update: bool,
}

impl Snapshots {
    fn of(path: &str, update: bool) -> Snapshots {
        let real = std::fs::canonicalize(path).ok();
        let cwd = std::env::current_dir().and_then(std::fs::canonicalize).ok();
        let under = (real.as_ref().zip(cwd.as_ref())).and_then(|(p, d)| p.strip_prefix(d).ok());
        let path = under.unwrap_or(Path::new(path));
        let dir = path.with_extension("");
        let stem = dir.file_name().unwrap_or_default();
        let dir = dir.with_file_name("snapshots").join(stem);
        Snapshots {
            dir: dos_to_slash(&dir.to_string_lossy()),
            update,
        }
    }

    /// The variables `std/test/snapshot` reads.
    fn env(&self) -> Vec<(String, String)> {
        let mode = match (self.update, std::env::var_os("CI")) {
            (true, _) => "update",
            (false, Some(ci)) if !ci.is_empty() && ci != "false" => "check",
            (false, _) => "new",
        };
        vec![
            ("VYRN_SNAPSHOTS".to_string(), self.dir.clone()),
            ("VYRN_SNAPSHOT_MODE".to_string(), mode.to_string()),
        ]
    }

    /// What to say of the snapshots after a run that opened `opened`. `whole` is
    /// whether every test of the file ran and passed, so a snapshot no test read has
    /// no reader; an update removes it.
    fn notes(&self, opened: Vec<(PathBuf, bool)>, whole: bool) -> Vec<String> {
        let count = |n: usize, what: &str| match n {
            1 => format!("1 snapshot {what}"),
            n => format!("{n} snapshots {what}"),
        };
        let root = std::env::current_dir().unwrap_or_default();
        let mut used = std::collections::BTreeMap::new();
        for (file, wrote) in opened {
            let rel = file.strip_prefix(&root).unwrap_or(&file);
            let rel = dos_to_slash(&rel.to_string_lossy());
            if rel.starts_with(&format!("{}/", self.dir)) {
                *used.entry(rel).or_insert(false) |= wrote;
            }
        }
        let mut notes = Vec::new();
        match used.values().filter(|w| **w).count() {
            0 => {}
            n => notes.push(format!("{} in {}", count(n, "written"), self.dir)),
        }
        let kept = match whole {
            true => files_under(Path::new(&self.dir), &[]),
            false => Vec::new(),
        };
        let unread: Vec<String> = kept.into_iter().filter(|f| !used.contains_key(f)).collect();
        if unread.is_empty() {
            return notes;
        }
        let names = unread.join(", ");
        if self.update {
            unread.iter().for_each(|f| {
                let _ = std::fs::remove_file(f);
            });
            notes.push(format!("{}: {names}", count(unread.len(), "removed")));
        } else {
            let unread = count(unread.len(), "that no test reads");
            notes.push(format!("{unread}, which --update removes: {names}"));
        }
        notes
    }
}

/// How to run one block: `std/test`'s `TestPlan`.
struct Plan {
    phase: String,
    skip: Option<String>,
    todo: bool,
    fails: bool,
    only: bool,
    attempts: u32,
    runs: u32,
    /// How many runs with other values a test that asks for values gets.
    cases: u32,
    /// In milliseconds; 0 where the block sets none.
    timeout: u64,
}

/// The milliseconds a run under `--fuzz` may take that nothing else limits.
const FUZZ_LIMIT: u64 = 5000;

/// The phases of `std/test`'s hooks, by the names its plan gives.
const BEFORE_ALL: &str = "before all";
const BEFORE_EACH: &str = "before each";
const AFTER_EACH: &str = "after each";
const AFTER_ALL: &str = "after all";

impl Plan {
    /// The plan of a block no mark changes, of `kind`.
    fn plain(kind: &str) -> Plan {
        Plan {
            phase: kind.to_string(),
            skip: None,
            todo: false,
            fails: false,
            only: false,
            attempts: 1,
            runs: 1,
            cases: cases::CASES,
            timeout: 0,
        }
    }

    fn read(text: &str) -> Option<Plan> {
        let doc = parse_json(text).ok()?;
        let flag = |k: &str| matches!(doc.get(k), Some(Json::Bool(true)));
        let num = |k: &str| match doc.get(k) {
            Some(Json::Num(n)) => Some(*n),
            _ => None,
        };
        Some(Plan {
            phase: doc.get("phase")?.as_str()?.to_string(),
            skip: doc.get("skip")?.as_str().map(str::to_string),
            todo: flag("todo"),
            fails: flag("fails"),
            only: flag("only"),
            attempts: num("attempts")?.max(1.0) as u32,
            runs: num("runs")?.max(1.0) as u32,
            cases: num("cases")?.max(1.0) as u32,
            timeout: num("timeout")?.max(0.0) as u64,
        })
    }

    fn hook(&self) -> bool {
        [BEFORE_ALL, BEFORE_EACH, AFTER_EACH, AFTER_ALL].contains(&&*self.phase)
    }

    /// Whether the block is left out: how, and why.
    fn left_out(&self) -> Option<(Status, String)> {
        match (&self.skip, self.todo) {
            (Some(why), _) => Some((Status::Skipped, why.clone())),
            (None, true) => Some((Status::Todo, String::new())),
            (None, false) => None,
        }
    }

    /// The part of the plan a hook cannot follow: it has no result of its own to run
    /// again for, and no test is chosen by it.
    fn beyond_a_hook(&self) -> Option<&'static str> {
        let asks = [
            (self.only, "`only`"),
            (self.fails, "`fails`"),
            (self.attempts > 1, "`attempts`"),
            (self.runs > 1, "`runs`"),
        ];
        asks.iter()
            .find(|(set, _)| self.hook() && *set)
            .map(|(_, name)| *name)
    }
}

/// Runs each block of the program that `doors` opens as compiled wasm and prints each as it
/// ends.
///
/// One module and one instance, with body `k` an export ([`door`]), so a body sees
/// the module state the one before it wrote. A trap ends the call, not the
/// instance: its message is the failure and the next body runs. A marked block
/// states its plan first, in an instance of its own, so a run starts from the
/// state the module's initializers wrote. `profile` is the instrument and the
/// source's stamp ([`keep_profile`]); a measured run is slower than a plain one,
/// so it has no time limit.
///
/// # Errors
///
/// The module does not compile or start: printed, exit 1.
fn run_bodies(
    p: &Project,
    path: &str,
    (mut prog, world): Loaded,
    kind: &str,
    doors: &Doors,
    profile: Option<(Instrument, String)>,
    asked: &Asked,
) -> Result<FileRun, ExitCode> {
    let bodies: Vec<NamedBlock> = doors.of(&prog).into_iter().cloned().collect();
    prog.host.cover = asked.covers() || asked.fuzz.is_some();
    prog.host.compares = asked.fuzz.is_some();
    let (main, world) = vyrn_lower::without_main(&mut prog, world);
    keep_to_exit(world.clone());
    // A body that reaches a `gen fn` compiles the module as a generator host;
    // otherwise it pays for no `vyrn_gen` import.
    let reach = vyrn_codegen::direct::gen_reach(&prog, &world);
    let generation = (0..bodies.len()).any(|k| reach.contains(&door(k)));
    let table = match &profile {
        Some(_) => cost_table(&prog, &world, path, false).0,
        None => Vec::new(),
    };
    let compiled = if generation {
        // Of a copy, because it makes the generators plain functions, which `Coverage` counts.
        let mut host = prog.clone();
        vyrn_genwasm::prepare(&mut host)
            .ok_or_else(|| "a `test` block calls a generator this route cannot compile".to_string())
            .and_then(|()| {
                vyrn_codegen::direct::compile_gen_host(&host).map_err(|e| match e {
                    vyrn_frontend::gen::GenError::Failed(e) => e,
                    vyrn_frontend::gen::GenError::Refused(ds) => {
                        ds.iter().map(|d| d.render()).collect()
                    }
                    vyrn_frontend::gen::GenError::Unchecked => {
                        "the engine asked to check a checked program".to_string()
                    }
                })
            })
    } else {
        p.compile(path, &prog, world)
    };
    let bytes = failed(compiled)?;
    let covered = wasmrun::custom_section(&bytes, vyrn_codegen::wasm::LINES_SECTION);
    let snapshots = Snapshots::of(path, asked.update);
    let mut how = wasmrun::Run {
        env: snapshots.env(),
        log_opens: true,
        argv: vec![path.to_string()],
        // Read per body: a trap's wording is the failure's message.
        capture_stderr: true,
        // A body's timers fire at once, in deadline order.
        virtual_clock: true,
        sampled: matches!(profile, Some((Instrument::Time, _))),
        ..Default::default()
    };
    let gen = || generation.then(|| vyrn_genwasm::GenState::new(&prog));

    let mut plans: Vec<Plan> = bodies.iter().map(|_| Plan::plain(kind)).collect();
    if bodies.iter().any(|b| b.marked) {
        let (mut res, _) = failed(wasmrun::start(&bytes, &how, gen()))?;
        for (k, b) in bodies.iter().enumerate().filter(|(_, b)| b.marked) {
            let said = res.ask_text(&plan_door(k), &[]);
            let plan = said.and_then(|t| Plan::read(&t).ok_or_else(|| format!("no plan: {t}")));
            let plan = plan.and_then(|p| match p.beyond_a_hook() {
                Some(part) => Err(format!(
                    "a hook runs {}, so its plan may set `skip`, `todo` and `timeout`, not {part}",
                    p.phase
                )),
                None => Ok(p),
            });
            plans[k] = failed(
                plan.map_err(|e| format!("{path}:{}: the marks of {:?}: {e}", b.line, b.name)),
            )?;
        }
    }
    let all = asked.timeout.or(asked.fuzz.map(|_| FUZZ_LIMIT));
    let limit = |k: usize| match (plans[k].timeout, all) {
        _ if profile.is_some() => None,
        (0, all) => all.map(Duration::from_millis),
        (own, _) => Some(Duration::from_millis(own)),
    };
    how.limited = (0..bodies.len()).any(|k| limit(k).is_some());
    // A test that asks for values prints only in the run its report shows.
    let draws = prog.functions.iter().any(|f| f.name == CASE_BEGIN);
    how.capture_stdout = draws;

    let (mut res, _) = failed(wasmrun::start(&bytes, &how, gen()))?;
    say(&res.drain_err());

    let hooks = |phase: &str| {
        (0..bodies.len())
            .filter(|&k| plans[k].phase == phase && plans[k].left_out().is_none())
            .collect()
    };
    let hooks: [Vec<usize>; 4] = [BEFORE_ALL, BEFORE_EACH, AFTER_EACH, AFTER_ALL].map(hooks);
    let mut tests: Vec<usize> = (0..bodies.len())
        .filter(|&k| !plans[k].hook())
        .filter(|&k| {
            asked
                .name
                .as_ref()
                .is_none_or(|s| bodies[k].name.contains(s))
        })
        .collect();
    let mut run = FileRun {
        file: path.to_string(),
        ..FileRun::default()
    };
    if tests.iter().any(|&k| plans[k].only) {
        let all = tests.len();
        tests.retain(|&k| plans[k].only);
        run.left_out = all - tests.len();
    }
    if let Some(seed) = asked.seed {
        shuffle(&mut tests, seed);
    }
    let runs = |k: &usize| plans[*k].left_out().is_none();
    let any = tests.iter().any(runs);

    let mocks = prog.functions.iter().any(|f| f.name == UNMOCK);

    // What the bodies wrote to standard error, where `draws` holds it back.
    let said = std::cell::RefCell::new(String::new());
    let hear = |res: &mut wasmrun::Resident| {
        let text = std::mem::take(&mut *said.borrow_mut());
        if draws {
            print_bytes(&res.drain_out());
            say(&text);
        }
    };
    // The failure of each body, or `None`. A hook's names the hook.
    let enter = |res: &mut wasmrun::Resident, k: usize| {
        res.limit(limit(k));
        let (rest, message) = res.call_body(&door(k));
        res.limit(None);
        // A trap wrote what the body printed.
        if message.is_none() {
            res.call_body(FLUSH_DOOR);
        }
        if !draws {
            say(&rest);
        }
        *said.borrow_mut() += &rest;
        message.map(|m| match plans[k].hook() {
            true => format!("{} {:?}: {m}", plans[k].phase, bodies[k].name),
            false => m,
        })
    };
    let told = |run: &mut FileRun, case: Case| {
        if let Some(live) = asked.told.live {
            use std::io::Write;
            let mut out = std::io::stdout().lock();
            let _ = out.write_all((live.each)(&case).as_bytes());
            let _ = out.flush();
        }
        run.cases.push(case);
    };
    let ends = |run: &mut FileRun, k: usize, status, message, runs, millis| {
        let case = Case {
            kind: plans[k].phase.clone(),
            name: bodies[k].name.clone(),
            line: bodies[k].line,
            status,
            message,
            runs,
            millis,
        };
        told(run, case);
    };
    let millis = |from: Instant| from.elapsed().as_secs_f64() * 1000.0;

    // A hook left out says so once, where any would run.
    for (k, plan) in plans.iter().enumerate().filter(|(_, p)| any && p.hook()) {
        if let Some((status, why)) = plan.left_out() {
            ends(&mut run, k, status, why, 0, 0.0);
        }
    }

    // A mock and the calls it saw end with the run they are of: each test's, with the
    // hooks around it, and each hook's around them all.
    let fresh = |res: &mut wasmrun::Resident| {
        if mocks {
            res.call_body(UNMOCK);
        }
    };

    // Why no test runs, once a hook before all of them failed.
    let mut stopped = None;
    for &k in hooks[0].iter().filter(|_| any) {
        let from = Instant::now();
        fresh(&mut res);
        let failure = enter(&mut res, k);
        hear(&mut res);
        if let (None, Some(m)) = (&stopped, failure) {
            stopped = Some(m.clone());
            ends(&mut run, k, Status::Failed, m, 1, millis(from));
        }
    }
    let source = match draws {
        true => std::fs::read_to_string(path).unwrap_or_default(),
        false => String::new(),
    };
    if draws {
        let sources = super::coverage::own_sources(&prog, path);
        failed(cases::words(&sources, &mut res))?;
    }
    let steers = match (&covered, asked.fuzz) {
        (Some(rows), Some(_)) => super::coverage::own_lines(&prog, path, rows),
        _ => Vec::new(),
    };
    let compared = wasmrun::custom_section(&bytes, vyrn_codegen::wasm::COMPARED_SECTION);
    let sites = match (&compared, asked.fuzz) {
        (Some(rows), Some(_)) => {
            let own = super::coverage::own_lines(&prog, path, rows);
            cases::Sites::of(rows, own, steers.len())
        }
        _ => Default::default(),
    };
    let kept = cases::Kept::of_file(path);
    // What the line counters held after the last case, and what to say of each fuzzed test.
    let (mut counted, mut fuzzed) = (Vec::new(), Vec::new());
    for &k in &tests {
        if run.count(Status::Failed) >= asked.bail {
            break;
        }
        let plan = &plans[k];
        let stop = |why: &String| (Status::Skipped, why.clone());
        let left = plan.left_out().or_else(|| stopped.as_ref().map(stop));
        if let Some((status, why)) = left {
            ends(&mut run, k, status, why, 0, 0.0);
            continue;
        }
        let from = Instant::now();
        // What failed of the test, and what of the hooks around it.
        let bare = |res: &mut wasmrun::Resident| {
            fresh(res);
            let mut around = hooks[1].iter().find_map(|&h| enter(res, h));
            let own = match around {
                None => enter(res, k),
                Some(_) => None,
            };
            // Each hook after runs, whatever failed before it.
            for &h in &hooks[2] {
                let after = enter(res, h);
                around = around.or(after);
            }
            (own, around)
        };
        let meant = |own: Option<String>| match (own, plan.fails) {
            (Some(_), true) => None,
            (None, true) => Some(cases::NEVER_FAILED.to_string()),
            (m, false) => m,
        };
        // The one run of a test that asked for no value.
        let mut first = None;
        if draws {
            // Each case starts from the state the test before left, so it fails alike again.
            let mark = res.mark();
            let mut one = |given: &Given| -> Result<Drawn, String> {
                if let Some(mark) = &mark {
                    res.back_to(mark);
                }
                given.tell(&mut res)?;
                if asked.fuzz.is_some() {
                    sites.take(&mut res);
                }
                let (own, around) = bare(&mut res);
                let (ran, seen) = match asked.fuzz {
                    Some(_) => sites.take(&mut res),
                    None => Default::default(),
                };
                let told = res.ask_text(CASE_TEXT, &[])?;
                let printed = res.drain_out();
                let text = std::mem::take(&mut *said.borrow_mut());
                let mut lines = match asked.fuzz {
                    Some(_) => cases::ran(&mut counted, res.line_counters(steers.len()), &steers),
                    None => Vec::new(),
                };
                lines.extend(ran);
                let mut case = Drawn::read(&told, own, around, (printed, text), lines)?;
                case.seen = seen;
                Ok(case)
            };
            let hunt = cases::Hunt {
                name: &bodies[k].name,
                cases: plan.cases,
                fails: plan.fails,
                seed: asked.seed.unwrap_or(0),
                source: &source,
                fuzz: asked.fuzz,
                kept: &kept,
            };
            match failed(hunt.test(&mut one))? {
                cases::Found::Plain(case) => {
                    print_bytes(&case.printed.0);
                    say(&case.printed.1);
                    first = Some((case.own, case.around));
                }
                cases::Found::Hunted(found) => {
                    print_bytes(&found.printed.0);
                    say(&found.printed.1);
                    fuzzed.extend(found.note);
                    let (status, message, ran) = match found.failure {
                        None => (Status::Passed, String::new(), found.runs),
                        Some(why) => (Status::Failed, why, 1),
                    };
                    ends(&mut run, k, status, message, ran, millis(from));
                    continue;
                }
            }
        }
        let mut once = || {
            let (own, around) = first.take().unwrap_or_else(|| bare(&mut res));
            hear(&mut res);
            around.or_else(|| meant(own))
        };
        let (mut ran, mut failure) = (0, None);
        for _ in 0..plan.runs {
            for _ in 0..plan.attempts {
                ran += 1;
                failure = once();
                if failure.is_none() {
                    break;
                }
            }
            if failure.is_some() {
                break;
            }
        }
        let status = match failure {
            None => Status::Passed,
            Some(_) => Status::Failed,
        };
        let message = failure.unwrap_or_default();
        ends(&mut run, k, status, message, ran, millis(from));
    }
    for &k in hooks[3].iter().filter(|_| any) {
        let from = Instant::now();
        fresh(&mut res);
        let failure = enter(&mut res, k);
        hear(&mut res);
        if let Some(m) = failure {
            ends(&mut run, k, Status::Failed, m, 1, millis(from));
        }
    }

    let whole = asked.name.is_none()
        && run.left_out == 0
        && run.cases.len() == tests.len()
        && run.cases.iter().all(|c| c.status == Status::Passed);
    if let Some(rows) = covered.as_ref().filter(|_| asked.covers()) {
        run.coverage = Coverage::read(&prog, main.as_ref(), path, res.line_counts(rows));
    }
    // What an audited build finds left. A call that trapped, in a test or a task, keeps what it
    // held.
    let failed = run.count(Status::Failed) > 0 || res.has_trapped();
    if vyrn_frontend::loader::audit_build(generation) && !failed {
        let from = Instant::now();
        let (said, left) = res.call_body(vyrn_codegen::wasm::LEFT_EXPORT);
        if left.is_some() {
            let case = Case {
                kind: kind.to_string(),
                name: "memory left".to_string(),
                line: 0,
                status: Status::Failed,
                message: said.trim().to_string(),
                runs: 1,
                millis: millis(from),
            };
            told(&mut run, case);
        }
    }
    run.notes = snapshots.notes(res.opened(), whole);
    run.notes.extend(fuzzed);

    if let Some(((_, stamp), measured)) = profile.zip(res.profile()) {
        let spelled = |name: &str| {
            let k = (0..bodies.len()).find(|k| door(*k) == name)?;
            Some(format!("{} {:?}", plans[k].phase, bodies[k].name))
        };
        // No program takes this argument, so a run of `main` never merges with one of tests.
        let args = [format!("vyrn {kind}")];
        keep_profile(measured, &prog, &table, &spelled, path, &args, stamp);
    }
    keep_to_exit((prog, main, res));
    Ok(run)
}

/// Passes what a guest wrote to standard output through.
fn print_bytes(bytes: &[u8]) {
    use std::io::Write;
    let mut out = std::io::stdout().lock();
    let _ = out.write_all(bytes);
    let _ = out.flush();
}

/// Passes what a guest wrote to standard error through.
fn say(text: &str) {
    use std::io::Write;
    let mut stderr = std::io::stderr().lock();
    let _ = stderr.write_all(text.as_bytes());
    let _ = stderr.flush();
}

/// Every module of the project in `dir`. A directory below it that holds its own
/// `vyrn.json` or `Cargo.toml` is another project and is skipped.
fn modules_under(dir: &str) -> Vec<String> {
    let base = Path::new(dir);
    let nested = |f: &str| {
        let above = Path::new(f).ancestors().skip(1);
        let apart = |a: &Path| {
            ["vyrn.json", "Cargo.toml"]
                .iter()
                .any(|m| a.join(m).is_file())
        };
        above.take_while(|a| *a != base).any(apart)
    };
    let mut out = files_under(base, &["vyrn"]);
    out.retain(|f| !nested(f));
    out
}

/// The files `paths` names: each file, and under each directory every module that
/// declares a `test` ([`modules_under`]). A module that does not lex counts, so its
/// error is reported.
fn test_files(paths: &[String]) -> Vec<String> {
    let declares_test = |f: &str| {
        let src = std::fs::read_to_string(f).unwrap_or_default();
        vyrn_frontend::lexer::lex(&src).map_or(true, |t| {
            !vyrn_frontend::parser::parse_accum(t).0.tests.is_empty()
        })
    };
    let mut out: Vec<String> = Vec::new();
    for path in paths {
        if !Path::new(path).is_dir() {
            out.push(path.clone());
            continue;
        }
        out.extend(modules_under(path).into_iter().filter(|f| declares_test(f)));
    }
    let mut seen = vyrn_frontend::hash::QuickSet::default();
    out.retain(|f| seen.insert(f.clone()));
    out
}

/// `--shard 2/5`: every fifth file from the second on.
fn shard(call: &Call, files: Vec<String>) -> Result<Vec<String>, ExitCode> {
    let Some(spec) = call.value("--shard") else {
        return Ok(files);
    };
    let parts = (spec.split_once('/')).and_then(|(i, n)| Some((i.parse().ok()?, n.parse().ok()?)));
    match parts {
        Some((i, n)) if (1..=n).contains(&i) => {
            let nth = files
                .into_iter()
                .enumerate()
                .filter(|(k, _)| k % n == i - 1);
            Ok(nth.map(|(_, f)| f).collect())
        }
        _ => Err(call.refuse("--shard needs i/n, such as 1/4")),
    }
}

/// What a child printed, and the results it wrote.
struct Child {
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    run: FileRun,
}

/// Runs each file of `paths` in a child `vyrn test` of its own, `--jobs` at a time,
/// and prints each one's output whole, in the order of the paths.
///
/// The largest files start first, because the last to end decides how long the run
/// takes.
fn many(call: &Call, asked: &Asked, paths: &[String]) -> Outcome {
    use std::io::Write;
    use std::sync::atomic::{AtomicUsize, Ordering};
    let files = shard(call, test_files(paths))?;
    let jobs = match call.parsed::<usize>("--jobs", "a positive number")? {
        Some(0) => return Err(call.refuse("--jobs needs a positive number")),
        Some(n) => n,
        None => std::thread::available_parallelism().map_or(1, |n| n.get()),
    };
    let exe = failed(std::env::current_exe())?;
    let base = match paths {
        [dir] if Path::new(dir).is_dir() => format!("{}/", dos_to_slash(dir).trim_end_matches('/')),
        _ => String::new(),
    };
    let size = |k: &usize| std::fs::metadata(&files[*k]).map_or(0, |m| m.len());
    let mut queue: Vec<usize> = (0..files.len()).collect();
    queue.sort_by_key(|k| std::cmp::Reverse(size(k)));
    let (next, bad) = (AtomicUsize::new(0), AtomicUsize::new(0));
    let flags = child_flags(call, asked);
    let covers = asked.covers();
    let (send, done) = std::sync::mpsc::channel::<(usize, Child)>();
    let mut runs: Vec<Option<FileRun>> = files.iter().map(|_| None).collect();
    let (mut modules, mut failures) = (0, 0);
    std::thread::scope(|scope| {
        for _ in 0..jobs.min(files.len()) {
            let send = send.clone();
            let (queue, files, next, bad, flags, exe) = (&queue, &files, &next, &bad, &flags, &exe);
            scope.spawn(move || {
                while let Some(&k) = queue.get(next.fetch_add(1, Ordering::Relaxed)) {
                    if bad.load(Ordering::Relaxed) >= asked.bail {
                        break;
                    }
                    let child = run_child(exe, flags, &files[k], covers);
                    let broken = usize::from(child.run.broken.is_some());
                    bad.fetch_add(child.run.count(Status::Failed) + broken, Ordering::Relaxed);
                    if send.send((k, child)).is_err() {
                        break;
                    }
                }
            });
        }
        drop(send);
        let mut waiting: std::collections::BTreeMap<usize, Child> = Default::default();
        let mut at = 0;
        let mut print = |k: usize, child: Child| {
            let rel = files[k].strip_prefix(&base).unwrap_or(&files[k]);
            let mut out = std::io::stdout().lock();
            if asked.told.live.is_some() {
                let _ = writeln!(out, "{}{rel}", if modules == 0 { "" } else { "\n" });
                let _ = out.write_all(&child.stdout);
            }
            let _ = out.flush();
            let _ = std::io::stderr().lock().write_all(&child.stderr);
            modules += 1;
            failures += usize::from(!child.run.ok());
            runs[k] = Some(FileRun {
                file: rel.to_string(),
                ..child.run
            });
        };
        for (k, child) in done {
            waiting.insert(k, child);
            while let Some(child) = waiting.remove(&at) {
                print(at, child);
                at += 1;
            }
        }
        // `--bail` left gaps before these.
        for (k, child) in waiting {
            print(k, child);
        }
    });
    let mut runs: Vec<FileRun> = runs.into_iter().flatten().collect();
    if asked.told.live.is_some() {
        println!("\n{modules} modules, {failures} failed");
    }
    // One file may be in the coverage of several runs, so the first holds it all.
    let mut all = Coverage::default();
    (runs.iter_mut()).for_each(|r| all.merge(std::mem::take(&mut r.coverage)));
    if covers {
        let dirs = paths.iter().filter(|p| Path::new(p).is_dir());
        dirs.flat_map(|dir| modules_under(dir))
            .for_each(|f| all.add_unloaded(&f));
    }
    let enough = asked.covered(&all);
    if let Some(first) = runs.first_mut() {
        first.coverage = all;
    }
    Ok(match asked.told.write(&runs) && failures == 0 && enough {
        true => ExitCode::SUCCESS,
        false => ExitCode::FAILURE,
    })
}

/// The flags a child takes from this command line: all but those that choose the
/// files and the reporters.
fn child_flags(call: &Call, asked: &Asked) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let own = [
        "--jobs",
        "--shard",
        "--reporter",
        "--shuffle",
        "--seed",
        "--coverage",
        "--min-coverage",
    ];
    for (flag, value) in call.given.iter().filter(|g| !own.contains(&g.0)) {
        out.push(flag.to_string());
        out.extend(value.clone());
    }
    if let Some(seed) = asked.seed {
        out.extend(["--seed".to_string(), seed.to_string()]);
    }
    let global = [
        (call.flags.offline, "--offline"),
        (call.flags.deny_warnings, "--deny-warnings"),
    ];
    out.extend(global.iter().filter(|g| g.0).map(|g| g.1.to_string()));
    out.extend((PROFILE.iter().filter(|p| Some(p.1) == call.flags.profile)).map(|p| p.0.into()));
    if let Some(live) = asked.told.live {
        out.extend(["--reporter".to_string(), live.name.to_string()]);
    }
    out
}

fn run_child(exe: &Path, flags: &[String], file: &str, covers: bool) -> Child {
    static NTH: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let nth = NTH.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let document = |name: &str| {
        let file = format!("vyrn-test-{}-{nth}.{name}", std::process::id());
        std::env::temp_dir().join(file)
    };
    let (results, lines) = (document("json"), document(LCOV));
    let mut child = Command::new(exe);
    child.arg("test").arg(file).args(flags);
    child.args(["--reporter", &format!("json={}", results.display())]);
    if covers {
        child.args(["--reporter", &format!("{LCOV}={}", lines.display())]);
    }
    let ran = child.stdin(std::process::Stdio::null()).output();
    let take = |file: &Path| {
        let text = std::fs::read_to_string(file).ok();
        let _ = std::fs::remove_file(file);
        text
    };
    let (read, lines) = (take(&results), take(&lines));
    let broken = |why: String| FileRun {
        file: file.to_string(),
        broken: Some(why),
        ..FileRun::default()
    };
    match ran {
        Err(e) => Child {
            stdout: Vec::new(),
            stderr: format!("error: cannot start {}: {e}\n", exe.display()).into_bytes(),
            run: broken(e.to_string()),
        },
        Ok(out) => {
            let mut run = read.and_then(|t| read_json(&t)).unwrap_or_else(|| {
                let said = String::from_utf8_lossy(&out.stderr).trim().to_string();
                broken(match said.is_empty() {
                    true => format!("the test process ended: {}", out.status),
                    false => said,
                })
            });
            run.coverage = Coverage::read_lcov(&lines.unwrap_or_default());
            Child {
                stdout: out.stdout,
                stderr: out.stderr,
                run,
            }
        }
    }
}
