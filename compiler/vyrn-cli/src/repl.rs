//! `vyrn repl`: reads an entry, runs it and shows its value, again and again.

mod session;

use super::{read_source, said, Call, Outcome, Project};
use session::{Answer, Session};
use std::cell::RefCell;
use std::io::{BufRead, IsTerminal};
use std::path::PathBuf;
use std::process::ExitCode;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use vyrn_cli::wasmrun::entries;
use vyrn_frontend::lexer::{lex, Tok};
use vyrn_frontend::recognizer::pieces;
use vyrn_frontend::rules::Rule;

/// A line that starts with `:` and one of these is no program text.
const COMMANDS: &[(&str, &str, &str)] = &[
    (
        "type",
        "expression",
        "shows the type of an expression without running it",
    ),
    (
        "list",
        "",
        "shows the declarations and the statements that ran, as a program",
    ),
    ("variables", "", "shows each variable and its type"),
    (
        "load",
        "file.vyrn",
        "enters a file's declarations and statements, without its `main`",
    ),
    ("save", "file.vyrn", "writes what `:list` shows"),
    ("reset", "", "forgets everything"),
    ("help", "", "shows this list"),
    ("quit", "", "leaves; so does Ctrl-D"),
];

pub fn repl_cmd(call: &Call) -> Outcome {
    let p = Project::of(None, call.flags.clone())?;
    let failed = |e: String| {
        said(e);
        ExitCode::FAILURE
    };
    let mut session = Session::new(&p).map_err(failed)?;
    let mut fine = true;
    if !std::io::stdin().is_terminal() {
        let mut entry = String::new();
        for line in std::io::stdin().lock().lines() {
            entry += &line.map_err(|e| failed(e.to_string()))?;
            if is_open(&entry) {
                entry.push('\n');
                continue;
            }
            match answer(&p, &mut session, &entry).map_err(failed)? {
                Turn::Fine => {}
                Turn::Failed => fine = false,
                Turn::Quit => return Ok(ended(fine)),
            }
            entry.clear();
        }
        if !entry.trim().is_empty() {
            let last = answer(&p, &mut session, &entry).map_err(failed)?;
            fine &= !matches!(last, Turn::Failed);
        }
        return Ok(ended(fine));
    }
    on_interrupt();
    println!(
        "Vyrn {}. `:help` lists the commands.",
        env!("CARGO_PKG_VERSION")
    );
    let names = Rc::new(RefCell::new(Vec::new()));
    let config = rustyline::Config::builder()
        .completion_type(rustyline::CompletionType::List)
        .auto_add_history(true)
        .build();
    let mut editor = rustyline::Editor::<Helper, _>::with_config(config)
        .map_err(|e| failed(format!("this terminal: {e}")))?;
    editor.set_helper(Some(Helper {
        names: names.clone(),
    }));
    let history = vyrn_frontend::manifest::repl_history();
    let _ = history.parent().map(std::fs::create_dir_all);
    let _ = editor.load_history(&history);
    loop {
        *names.borrow_mut() = session.names().map(str::to_string).collect();
        let entry = match editor.readline(&format!("{}> ", session.line())) {
            Ok(entry) => entry,
            Err(rustyline::error::ReadlineError::Interrupted) => continue,
            Err(_) => break,
        };
        // Before the entry runs, which may end this process.
        let _ = editor.append_history(&history);
        entries::ready();
        RUNNING.store(true, Ordering::Relaxed);
        let turn = answer(&p, &mut session, &entry);
        RUNNING.store(false, Ordering::Relaxed);
        if let Turn::Quit = turn.map_err(failed)? {
            break;
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn ended(fine: bool) -> ExitCode {
    match fine {
        true => ExitCode::SUCCESS,
        false => ExitCode::FAILURE,
    }
}

enum Turn {
    Fine,
    Failed,
    Quit,
}

/// Runs one entry or command and prints what it answers. `Err` ends the session.
fn answer<'p>(p: &'p Project, session: &mut Session<'p>, entry: &str) -> Result<Turn, String> {
    let entry = entry.trim_end();
    if entry.trim().is_empty() {
        return Ok(Turn::Fine);
    }
    let Some(command) = entry.trim_start().strip_prefix(':') else {
        let answers = session.enter(entry)?;
        return Ok(show(&answers));
    };
    let (name, rest) = command
        .split_once(char::is_whitespace)
        .unwrap_or((command, ""));
    let rest = rest.trim();
    let mut found = COMMANDS
        .iter()
        .filter(|c| c.0.starts_with(name) && !name.is_empty());
    match (found.next().map(|c| c.0), rest) {
        (Some("type"), e) if !e.is_empty() => println!("{}", session.type_of(e)),
        (Some("list"), _) => print!("{}", session.text()),
        (Some("variables"), _) => session.variables().iter().for_each(|v| println!("{v}")),
        (Some("load"), file) if !file.is_empty() => {
            let Ok(text) = read_source(file) else {
                return Ok(Turn::Failed);
            };
            let dir = PathBuf::from(file);
            let dir = dir.parent().map(|d| d.to_string_lossy().replace('\\', "/"));
            let dir = dir.filter(|d| !d.is_empty()).unwrap_or_else(|| ".".into());
            let answers = session.load(&text, &dir)?;
            return Ok(show(&answers));
        }
        (Some("save"), file) if !file.is_empty() => {
            if let Err(e) = std::fs::write(file, session.text()) {
                said(format!("cannot write {file}: {e}"));
                return Ok(Turn::Failed);
            }
        }
        (Some("reset"), _) => *session = Session::new(p)?,
        (Some("quit"), _) => return Ok(Turn::Quit),
        (Some("help"), _) => {
            for (name, takes, what) in COMMANDS {
                println!("  {:<17} {what}", format!(":{name} {takes}"));
            }
            println!("Anything else is Vyrn. `it` is the last value.");
        }
        (Some(c), _) => {
            let takes = COMMANDS.iter().find(|r| r.0 == c).map_or("", |r| r.1);
            said(format!("`:{c}` takes: {takes}"));
            return Ok(Turn::Failed);
        }
        (None, _) => {
            said(format!("no command `:{name}`; `:help` lists them"));
            return Ok(Turn::Failed);
        }
    }
    Ok(Turn::Fine)
}

fn show(answers: &[Answer]) -> Turn {
    let mut turn = Turn::Fine;
    for a in answers {
        match a {
            Answer::Nothing => {}
            Answer::Value(v) => println!("{v}"),
            Answer::Note(n) => println!("{n}"),
            Answer::Refused(why) => {
                eprintln!("{why}");
                turn = Turn::Failed;
            }
            Answer::Stopped => println!("stopped"),
            Answer::Failed => turn = Turn::Failed,
        }
    }
    turn
}

/// Whether `entry` ends inside a declaration, a statement or a string of many lines.
fn is_open(entry: &str) -> bool {
    if entry.trim_start().starts_with(':') {
        return false;
    }
    let tokens = match lex(entry) {
        Ok(t) => t,
        Err(d) => {
            let string = matches!(d.rule, Some(Rule::UnterminatedString { .. }));
            return string && entry.contains("\"\"\"");
        }
    };
    let end = tokens.last().filter(|t| t.tok == Tok::Eof);
    let end = end.map(|t| (t.line, t.col));
    pieces(&tokens).is_err_and(|d| Some((d.line, d.col)) == end)
}

/// Whether an entry runs, which Ctrl-C then ends.
static RUNNING: AtomicBool = AtomicBool::new(false);

/// Ends the entry that runs. The second time, or with none, ends the process: an entry inside a
/// call of the host's, such as a read of a file, does not look.
extern "C" fn interrupted(_: i32) -> i32 {
    extern "C" {
        fn _exit(code: i32) -> !;
    }
    if !RUNNING.swap(false, Ordering::Relaxed) {
        // SAFETY: `_exit` takes any code and touches no state of this process.
        unsafe { _exit(130) }
    }
    entries::stop();
    1
}

#[cfg(unix)]
fn on_interrupt() {
    extern "C" {
        fn signal(signal: i32, handler: extern "C" fn(i32) -> i32) -> usize;
    }
    const SIGINT: i32 = 2;
    // SAFETY: the handler stores two atomics or leaves, which a signal may do anywhere. C
    // ignores its result.
    unsafe {
        signal(SIGINT, interrupted);
    }
}

#[cfg(windows)]
fn on_interrupt() {
    #[link(name = "kernel32")]
    extern "system" {
        fn SetConsoleCtrlHandler(handler: extern "system" fn(u32) -> i32, add: i32) -> i32;
    }
    extern "system" fn handler(_: u32) -> i32 {
        interrupted(0)
    }
    // SAFETY: the handler lives as long as the process and touches atomics alone.
    unsafe {
        SetConsoleCtrlHandler(handler, 1);
    }
}

/// What the line editor asks about the text at the prompt.
struct Helper {
    /// The names of the session.
    names: Rc<RefCell<Vec<String>>>,
}

impl rustyline::Helper for Helper {}
impl rustyline::hint::Hinter for Helper {
    type Hint = String;
}
impl rustyline::highlight::Highlighter for Helper {}

impl rustyline::validate::Validator for Helper {
    fn validate(
        &self,
        ctx: &mut rustyline::validate::ValidationContext,
    ) -> rustyline::Result<rustyline::validate::ValidationResult> {
        use rustyline::validate::ValidationResult::{Incomplete, Valid};
        let text = ctx.input();
        // An empty line enters what is there.
        let done = text.ends_with('\n') || !is_open(text);
        Ok(if done { Valid(None) } else { Incomplete })
    }
}

impl rustyline::completion::Completer for Helper {
    type Candidate = String;

    fn complete(
        &self,
        line: &str,
        pos: usize,
        _: &rustyline::Context<'_>,
    ) -> rustyline::Result<(usize, Vec<String>)> {
        let word = |c: char| c.is_alphanumeric() || c == '_';
        let head = &line[..pos];
        let start = head.rfind(|c| !word(c)).map_or(0, |i| {
            i + head[i..].chars().next().map_or(0, char::len_utf8)
        });
        let begun = &head[start..];
        let mut out: Vec<String> = match head[..start].trim_start() {
            ":" => COMMANDS.iter().map(|c| c.0.to_string()).collect(),
            _ => self.names.borrow().clone(),
        };
        out.retain(|n| n.starts_with(begun));
        out.sort();
        out.dedup();
        Ok((start, out))
    }
}
