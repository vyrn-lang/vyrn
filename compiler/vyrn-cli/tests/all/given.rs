//! Under `vyrn check` a non-generic std function is given: its stored row
//! stands for its body (`loader::std_given`), and a written impl method's
//! row is served in place of its build (`stdrows::Given::serve`). Under
//! `Host::Emit` a std body no run reaches is given (`loader::parse_reached`).
//! A `Host::Report` load gives nothing and builds every body it links. Each
//! corpus root `scripts/check-corpus.sh` walks is loaded under the three
//! hosts, and under `Host::Check` twice, because a std body naming its module
//! state is given only once its module's closed entry is written
//! (`loader::read_closed`). Each giving load must print the built load's
//! diagnostics, warnings and verdict: a given body's stored verdict is the
//! verdict its build gives in that program. The editor's judgment memo
//! (`movecheck::Judgments`) is held to the same: each root is analysed twice
//! in one session that arms it, under `Host::Check` and under `Host::Emit`,
//! and the second analysis, served the first's verdicts and fact summaries,
//! must print what the first printed, as after an editor restart. Over the
//! corpus, the second analyses must be served at least one body.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Mutex;

use vyrn_frontend::movecheck::{declare, Host};
use vyrn_frontend::session::Session;

use crate::common;
use common::roots_in;

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn slash(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

/// The options `vyrn check` loads `path` with, in `session` where one is given.
fn options(
    path: &Path,
    session: Option<&std::sync::Arc<Session>>,
) -> vyrn_frontend::loader::LoadOptions {
    let mut opts = vyrn_frontend::loader::LoadOptions {
        std_root: Some(slash(&repo_root().join("std"))),
        expansions: vyrn_frontend::project::Expansions::shared(),
        session: session.cloned(),
        ..Default::default()
    };
    let dir = path.parent().expect("a file has a directory");
    vyrn_lower::read_documents();
    if let Ok(Some(m)) = vyrn_frontend::manifest::find(dir) {
        m.load_options(&mut opts);
    }
    opts
}

/// The diagnostics the editor shows for `path` under `host`, analysed in
/// `session`.
fn editor(path: &Path, host: Host, session: &std::sync::Arc<Session>) -> String {
    declare(host);
    let src = std::fs::read_to_string(path).expect("the root reads");
    let opts = options(path, Some(session));
    let engine = vyrn_genwasm::engine();
    let resolver = vyrn_frontend::loader::DiskResolver;
    let root = slash(path);
    let linker = Some((root.as_str(), &opts, &resolver as _));
    let a = vyrn_frontend::analyze_judged(&src, linker, Some(&*engine), &vyrn_lower::JUDGE);
    a.diagnostics
        .iter()
        .map(|d| {
            format!(
                "{d:?}
"
            )
        })
        .collect()
}

/// What `vyrn check` decides of `path` under `host`: each diagnostic and
/// warning of the load, then the instantiation check's error, then `ok` or
/// `refused`.
fn verdict(path: &Path, host: Host) -> String {
    declare(host);
    let src = std::fs::read_to_string(path).expect("the root reads");
    let opts = options(path, None);
    let engine = vyrn_genwasm::engine();
    let resolver = vyrn_frontend::loader::DiskResolver;
    let (loaded, warnings) =
        vyrn_lower::load_warned(&src, &slash(path), &opts, &resolver, Some(&*engine));
    let mut out: String = warnings.iter().map(|w| format!("{w:?}\n")).collect();
    match loaded {
        Ok((program, world)) => match vyrn_codegen::check_instantiations(&program, &world) {
            Ok(()) => out += "ok\n",
            Err(e) => out += &format!("{e}\nrefused\n"),
        },
        Err(ds) => {
            out.extend(ds.iter().map(|d| format!("{d:?}\n")));
            out += "refused\n";
        }
    }
    out
}

/// The roots whose `Host::Check` and built loads may print different
/// diagnostics, each with its reason. Both loads still reach one verdict, and a root that agrees again
/// fails until it leaves this list.
const KNOWN: &[(&str, &str)] = &[];

/// The last line of a [`verdict`]: `ok` or `refused`.
fn last(v: &str) -> &str {
    v.lines().last().unwrap_or("")
}

/// A std gen fn whose name a program spells stays linked, and a load that builds it
/// links what it calls: `row` of `std/database/sql` decodes an annotation with `fromJson`.
#[test]
fn a_built_std_generator_links_what_it_calls() {
    let dir = common::scratch("stdgen");
    let path = dir.join("main.vyrn");
    let src = "import { sql } from \"std/database/sql\"\n\
               fn main() -> Int64 {\n    \
               let row = sql\"a \\{1}\".values.length\n    \
               return row - 1\n}\n";
    std::fs::write(&path, src).expect("write the program");
    for host in [Host::Check, Host::Report, Host::Emit] {
        assert_eq!(verdict(&path, host), "ok\n", "{host:?}");
    }
}

#[test]
#[ignore = "checks every corpus root three times; run explicitly: cargo test -p vyrn-cli --test all -- --ignored given::"]
fn every_given_verdict_is_the_built_one() {
    let mut roots = Vec::new();
    for dir in ["examples", "std", "site", "compiler/vyrn-cli/tests"] {
        roots_in(&repo_root().join(dir), &mut roots);
    }
    roots.sort();
    for (k, _) in KNOWN {
        assert!(
            roots.contains(&repo_root().join(k)),
            "KNOWN names no root: {k}"
        );
    }
    let next = AtomicUsize::new(0);
    let moved = Mutex::new(Vec::new());
    // The bodies the second analyses were served from the memo, over every root.
    let served_bodies = AtomicU64::new(0);
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    std::thread::scope(|s| {
        for _ in 0..threads {
            // A debug build lowers the deepest roots past the default thread
            // stack; `fnverdicts` reserves the same.
            let deep =
                std::thread::Builder::new().stack_size(vyrn_frontend::trap::DEEP_STACK_BYTES);
            deep.spawn_scoped(s, || {
                while let Some(path) = roots.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let built = verdict(path, Host::Report);
                    let rel = slash(path.strip_prefix(repo_root()).expect("under the repo"));
                    let unrun = verdict(path, Host::Emit);
                    let unrun = common::first_diff(&rel, "unrun given", &unrun, "built", &built);
                    let known = KNOWN.iter().any(|(k, _)| *k == rel);
                    let mut diffs: Vec<String> = unrun.into_iter().collect();
                    for (host, label) in [(Host::Check, "memo"), (Host::Emit, "unrun memo")] {
                        let session = Session::new(true);
                        let first = editor(path, host, &session);
                        vyrn_frontend::movecheck::reset_judgment_tally();
                        let served = editor(path, host, &session);
                        let (_, reused) = vyrn_frontend::movecheck::judgment_tally();
                        served_bodies.fetch_add(reused, Ordering::Relaxed);
                        let label = format!("{label} served");
                        diffs.extend(common::first_diff(
                            &rel,
                            &label,
                            &served,
                            "restarted",
                            &first,
                        ));
                    }
                    for label in ["given", "given again"] {
                        let given = verdict(path, Host::Check);
                        let d = common::first_diff(&rel, label, &given, "built", &built);
                        diffs.extend(match (known, d) {
                            (true, Some(_)) if last(&given) == last(&built) => None,
                            (true, None) => {
                                Some(format!("  {rel}: agrees; remove it from KNOWN\n"))
                            }
                            (_, d) => d,
                        });
                    }
                    moved.lock().expect("no worker panicked").extend(diffs);
                }
            })
            .expect("a worker starts");
        }
    });
    assert!(
        served_bodies.into_inner() > 0,
        "no second analysis was served a body from the memo"
    );
    let mut moved = moved.into_inner().expect("no worker panicked");
    moved.sort();
    assert!(
        moved.is_empty(),
        "{} of {} roots print another verdict with every body built\n{}",
        moved.len(),
        roots.len(),
        moved.join("\n")
    );
}
