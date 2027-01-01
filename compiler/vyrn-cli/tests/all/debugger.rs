//! `vyrn debug`, driven as an editor drives it: each test plays a list of requests and
//! compares what came back, written as text.

use crate::common::{examples_dir, scratch, vyrn, Scratch};
use std::collections::VecDeque;
use std::fmt::Write as _;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Stdio};
use std::sync::mpsc::{channel, Receiver};
use std::time::Duration;
use vyrn_frontend::schema::{parse_json, Json};

/// Long past any answer; a session that says nothing fails instead of hanging.
const PATIENCE: Duration = Duration::from_secs(60);

struct Adapter {
    child: Child,
    to: ChildStdin,
    from: Receiver<Json>,
    /// What arrived before it was asked for.
    early: VecDeque<Json>,
    seq: u32,
    /// What the program wrote to standard output and to standard error, then the
    /// session's own messages.
    wrote: [String; 3],
}

fn word<'a>(m: &'a Json, key: &str) -> &'a str {
    m.get(key).and_then(Json::as_str).unwrap_or_default()
}

fn count(m: &Json, key: &str) -> i64 {
    match m.get(key) {
        Some(Json::Num(n)) => *n as i64,
        _ => -1,
    }
}

fn items<'a>(m: &'a Json, key: &str) -> &'a [Json] {
    match m.get(key) {
        Some(Json::Arr(items)) => items,
        _ => &[],
    }
}

fn quoted(s: &str) -> String {
    Json::Str(s.to_string()).to_string()
}

impl Adapter {
    fn new(env: &[(&str, &str)]) -> Adapter {
        let mut child = (vyrn().arg("debug").envs(env.iter().copied()))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("vyrn starts");
        let to = child.stdin.take().unwrap();
        let mut out = BufReader::new(child.stdout.take().unwrap());
        let (send, from) = channel();
        std::thread::spawn(move || loop {
            let (mut length, mut line) = (0, String::new());
            while out.read_line(&mut line).is_ok_and(|n| n > 2) {
                if let Some(n) = line.strip_prefix("Content-Length: ") {
                    length = n.trim().parse().expect("a length");
                }
                line.clear();
            }
            if length == 0 {
                return;
            }
            let mut body = vec![0; length];
            out.read_exact(&mut body).expect("a whole message");
            let message = parse_json(std::str::from_utf8(&body).unwrap()).expect("JSON");
            if send.send(message).is_err() {
                return;
            }
        });
        Adapter {
            child,
            to,
            from,
            early: VecDeque::new(),
            seq: 0,
            wrote: Default::default(),
        }
    }

    fn wait(&mut self, what: &str, is: impl Fn(&Json) -> bool) -> Json {
        if let Some(i) = self.early.iter().position(&is) {
            return self.early.remove(i).unwrap();
        }
        loop {
            let m = (self.from.recv_timeout(PATIENCE))
                .unwrap_or_else(|_| panic!("no {what}; the program wrote {:?}", self.wrote));
            if word(&m, "event") == "output" {
                let body = m.get("body").unwrap();
                let streams = ["stdout", "stderr"];
                let which = streams
                    .iter()
                    .position(|s| *s == word(body, "category"))
                    .unwrap_or(2);
                self.wrote[which] += word(body, "output");
            } else if is(&m) {
                return m;
            } else {
                self.early.push_back(m);
            }
        }
    }

    /// The body of the answer to `command`, or why it was refused.
    fn ask(&mut self, command: &str, args: &str) -> Result<Json, String> {
        self.seq += 1;
        let seq = self.seq;
        let body = format!(
            r#"{{"seq":{seq},"type":"request","command":"{command}","arguments":{{{args}}}}}"#
        );
        write!(self.to, "Content-Length: {}\r\n\r\n{body}", body.len()).unwrap();
        self.to.flush().unwrap();
        let m = self.wait(command, |m| count(m, "request_seq") == seq as i64);
        match m.get("success") {
            Some(Json::Bool(true)) => Ok(m.get("body").cloned().unwrap_or(Json::Null)),
            _ => Err(word(&m, "message").to_string()),
        }
    }

    fn get(&mut self, command: &str, args: &str) -> Json {
        self.ask(command, args)
            .unwrap_or_else(|e| panic!("{command}: {e}"))
    }

    fn event(&mut self, names: &[&str]) -> Json {
        self.wait(&names.join(" or "), |m| names.contains(&word(m, "event")))
    }

    /// Starts `file` with breakpoints at `points`, each a line or the fields of one.
    fn start(&mut self, file: &Path, points: &[&str], launch: &str) -> String {
        self.get("initialize", r#""adapterID":"vyrn""#);
        let program = quoted(&file.to_string_lossy());
        self.get("launch", &format!(r#""program":{program}{launch}"#));
        self.event(&["initialized"]);
        let set = self.points(file, points);
        self.get("setExceptionBreakpoints", r#""filters":["trap"]"#);
        self.get("configurationDone", "");
        set
    }

    /// Where the breakpoints asked for in `file` landed; `-` for one with no code yet.
    fn points(&mut self, file: &Path, points: &[&str]) -> String {
        let points: Vec<String> = (points.iter())
            .map(|p| match p.parse::<u32>() {
                Ok(line) => format!(r#"{{"line":{line}}}"#),
                Err(_) => format!("{{{p}}}"),
            })
            .collect();
        let path = quoted(&file.to_string_lossy());
        let args = format!(
            r#""source":{{"path":{path}}},"breakpoints":[{}]"#,
            points.join(",")
        );
        let set = self.get("setBreakpoints", &args);
        (items(&set, "breakpoints").iter())
            .map(|b| match b.get("verified") {
                Some(Json::Bool(true)) => count(b, "line").to_string(),
                _ => "-".to_string(),
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// The next stop: why, and the program's calls, the innermost first. Or the exit code.
    fn stop(&mut self) -> String {
        let m = self.event(&["stopped", "exited"]);
        let body = m.get("body").unwrap();
        if word(&m, "event") == "exited" {
            return format!("exit {}", count(body, "exitCode"));
        }
        let mut said = word(body, "reason").to_string();
        if !word(body, "text").is_empty() {
            write!(said, " ({})", word(body, "text")).unwrap();
        }
        let stack = self.get("stackTrace", r#""threadId":1"#);
        let own = |f: &&Json| word(f, "presentationHint") != "subtle";
        for f in items(&stack, "stackFrames").iter().filter(own) {
            write!(said, " {}:{}", word(f, "name"), count(f, "line")).unwrap();
        }
        said
    }

    fn go(&mut self, how: &str) -> String {
        self.get(how, r#""threadId":1"#);
        self.stop()
    }

    /// The variables of the innermost call's scope `scope`, one `name: type = value` a line.
    fn variables(&mut self, scope: usize) -> String {
        let stack = self.get("stackTrace", r#""threadId":1"#);
        let frame = count(&items(&stack, "stackFrames")[0], "id");
        let scopes = self.get("scopes", &format!(r#""frameId":{frame}"#));
        let Some(scope) = items(&scopes, "scopes").get(scope) else {
            return String::new();
        };
        self.parts(count(scope, "variablesReference"))
    }

    fn parts(&mut self, of: i64) -> String {
        let got = self.get("variables", &format!(r#""variablesReference":{of}"#));
        (items(&got, "variables").iter())
            .map(|v| {
                format!(
                    "{}: {} = {}\n",
                    word(v, "name"),
                    word(v, "type"),
                    word(v, "value")
                )
            })
            .collect()
    }

    fn eval(&mut self, written: &str) -> String {
        let stack = self.get("stackTrace", r#""threadId":1"#);
        let frame = count(&items(&stack, "stackFrames")[0], "id");
        let args = format!(r#""expression":{},"frameId":{frame}"#, quoted(written));
        match self.ask("evaluate", &args) {
            Ok(got) => word(&got, "result").to_string(),
            Err(why) => format!("refused: {why}"),
        }
    }
}

impl Drop for Adapter {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn program(tag: &str, source: &str) -> (Scratch, PathBuf) {
    let dir = scratch(tag);
    let file = dir.join("app.vyrn");
    std::fs::write(&file, source).unwrap();
    (dir, file)
}

const VALUES: &str = r#"type Point = { x: Int64, name: String, on: Bool }
type Circle = { r: Float64 }
type Square = { side: Int32 }
type Shape = Circle | Square
type Tag = { of: String }
type Leaf = { v: Int64 }
type Node = { left: Array<Tree>, tag: String }
type Tree = Leaf | Node

let mut total = 0

impl Hashable for Tag {
    fn hash(self) -> UInt64 { return UInt64(self.of.byteLength) }
}
impl Eq for Tag {
    fn eq(self, other: Tag) -> Bool { return self.of == other.of }
}

fn main() -> Int64 {
    let p = Point { x: 3, name: "ann", on: true }
    let xs = [1, 2, 3]
    let mut m: Map<String, Int64> = [:]
    m["gone"] = 0 m["a"] = 1
    m["b"] = 2 m.remove("gone")
    let mut by: Map<Tag, Int64> = [:]
    by[Tag { of: "t" }] = 7
    let some: Option<Int64> = Some(7)
    let none: Option<Int64> = None
    let shape: Shape = Circle { r: 0.5 }
    let pair = (1, "x")
    let tree: Tree = Node { left: [Leaf { v: 1 }], tag: "root" }
    let small: UInt8 = 200
    let half: Float32 = 0.1
    let raw: Array<UInt8> = [1, 2]
    total = 6
    return total - 6
}
"#;

#[test]
fn a_stop_shows_each_variable_as_the_program_writes_it() {
    let (_dir, file) = program("debug-values", VALUES);
    let mut d = Adapter::new(&[]);
    assert_eq!(d.start(&file, &["36"], ""), "36");
    assert_eq!(d.stop(), "breakpoint main:36");
    let expected = r#"p: Point = Point { x: 3, name: "ann", on: true }
xs: Array<Int64, 3> = [1, 2, 3]
m: Map<String, Int64> = ["a": 1, "b": 2]
by: Map<Tag, Int64> = [Tag { of: "t" }: 7]
some: Option<Int64> = Some(7)
none: Option<Int64> = None
shape: Shape = Circle { r: 0.5 }
pair: (Int64, String) = (1, "x")
tree: Tree = Node { left: [Leaf { v: 1 }], tag: "root" }
small: UInt8 = 200
half: Float32 = 0.1
raw: Array<UInt8> = [1, 2]
"#;
    assert_eq!(d.variables(0), expected);
    assert_eq!(d.variables(1), "total: Int64 = 6\n");
    for (written, value) in [
        ("p.x + xs[1]", "5"),
        ("p.name == \"ann\" && !none", "refused: "),
        ("xs.length == 3", "true"),
        ("xs[9]", "refused: "),
        ("nope", "refused: "),
        ("main()", "refused: "),
        ("tree", r#"Node { left: [Leaf { v: 1 }], tag: "root" }"#),
    ] {
        let got = d.eval(written);
        match value {
            "refused: " => assert!(got.starts_with(value), "{written}: {got}"),
            _ => assert_eq!(got, value, "{written}"),
        }
    }
    assert_eq!(d.go("continue"), "exit 0");
}

const STEPS: &str = r#"import { Duration } from "std/time/duration"
import { sleep } from "std/task"

fn fact(n: Int64) -> Int64 {
    if n <= 1 {
        return 1
    }
    let below = fact(n - 1)
    return n * below
}

fn slow(n: Int64) -> Int64 {
    let before = n + 1
    await sleep(Duration.millis(5))
    return before * 2
}

fn twice(n: Int64, f: fn(Int64) -> Int64) -> Int64 {
    return f(f(n))
}

fn main() -> Int64 {
    let a = fact(3)
    let b = twice(a, x -> x + 1)
    let c = await slow(b)
    return c - 18
}
"#;

#[test]
fn steps_go_into_calls_over_them_and_out() {
    let (_dir, file) = program("debug-steps", STEPS);
    let mut d = Adapter::new(&[]);
    d.start(&file, &[], r#","stopOnEntry":true"#);
    assert_eq!(d.stop(), "entry main:23");
    for (how, at) in [
        ("stepIn", "step fact:5 main:23"),
        ("next", "step fact:8 main:23"),
        ("stepIn", "step fact:5 fact:8 main:23"),
        ("stepOut", "step fact:8 main:23"),
        // Over the inner calls, though they pass this line's successor too.
        ("next", "step fact:9 main:23"),
        ("stepOut", "step main:23"),
        ("next", "step main:24"),
        ("next", "step main:25"),
        ("stepIn", "step slow:13 main:25"),
        ("next", "step slow:14 main:25"),
        // The program waits here, and `main` runs it on.
        ("next", "step slow:15 main:25"),
    ] {
        assert_eq!(d.go(how), at, "after {how}");
    }
    assert_eq!(d.variables(0), "n: Int64 = 8\nbefore: Int64 = 9\n");
    assert_eq!(d.go("continue"), "exit 0");
}

const WAITS: &str = r#"import { Duration } from "std/time/duration"
import { sleep } from "std/task"
import { print } from "std/io"

fn slow(s: Int64) -> Int64 {
    let url = "u\{s}"
    let sizes = [s, s + 1]
    let gone = "g\{s}"
    let n = took(gone)
    await sleep(Duration.millis(2))
    let k = n + sizes[1]
    print("\{url} \{k}")
    return k
}

fn took(s: consume String) -> Int64 {
    return s.byteLength
}

fn main() -> Int64 {
    let xs: Array<Int64> = [2, 4, each(3, x -> x * 2)]
    let k = await slow(3)
    let long = "ab".repeat(40000)
    let other = long + "!"
    return k + xs.length + long.byteLength - other.byteLength - 8
}

fn each(n: Int64, f: fn(Int64) -> Int64) -> Int64 {
    return f(n)
}
"#;

const PUSHES: &str = r#"fn main() -> Int64 {
    let mut out: Array<Int64> = []
    for i in 0..3 { out.push(i * i) }
    let mut sum = 0
    for x in out {
        sum = sum + x
    }
    return sum - 5
}
"#;

/// A build joins the two loops, and then no array is left to show.
#[test]
fn an_array_that_a_build_joins_away_is_shown() {
    let (_dir, file) = program("debug-pushes", PUSHES);
    let mut d = Adapter::new(&[]);
    d.start(&file, &["6"], "");
    assert_eq!(d.stop(), "breakpoint main:6");
    assert_eq!(d.eval("out"), "[0, 1, 4]");
}

#[test]
fn a_value_that_outlives_a_wait_is_shown_after_it() {
    let (_dir, file) = program("debug-waits", WAITS);
    let mut d = Adapter::new(&[]);
    d.start(&file, &["12", "21", "25"], "");
    assert_eq!(d.stop(), "breakpoint main:21");
    assert_eq!(
        d.go("continue"),
        "breakpoint lambda in main:21 each:29 main:21"
    );
    d.points(&file, &[r#""line":12"#, r#""line":25"#]);
    assert_eq!(d.go("continue"), "breakpoint slow:12 main:22");
    assert_eq!(
        d.variables(0),
        "s: Int64 = 3\nurl: String = \"u3\"\nsizes: Array<Int64, 2> = [3, 4]\nn: Int64 = 2\nk: Int64 = 6\n"
    );
    assert_eq!(d.go("continue"), "breakpoint main:25");
    assert_eq!(d.eval("xs"), "[2, 4, 6]");
    assert_eq!(d.eval("long.byteLength"), "80000");
    assert_eq!(d.eval("long == other"), "false");
    assert!(d.eval("long.length").starts_with("refused: "));
    assert!(d.ask("scopes", r#""frameId":0"#).is_err());
    assert_eq!(d.go("continue"), "exit 0");
}

const LOOP: &str = r#"import { print } from "std/io"

fn main() -> Int64 {
    let mut acc = 0
    for i in 0..5 {
        // A comment holds no code.
        acc += i
        print("\{acc}")
    }
    return acc
}

fn never() -> Int64 {
    return 4
}
"#;

#[test]
fn a_breakpoint_takes_a_condition_a_count_or_a_message() {
    let (_dir, file) = program("debug-points", LOOP);
    let mut d = Adapter::new(&[]);
    // A line with no code gives its breakpoint to the next; `never` is not in the program.
    assert_eq!(d.start(&file, &["6", "14"], ""), "7 -");
    assert_eq!(d.stop(), "breakpoint main:7");
    assert_eq!(d.variables(0), "acc: Int64 = 0\ni: Int64 = 0\n");
    d.points(&file, &[r#""line":7,"condition":"i == 3""#]);
    assert_eq!(d.go("continue"), "breakpoint main:7");
    assert_eq!(d.variables(0), "acc: Int64 = 3\ni: Int64 = 3\n");
    d.points(
        &file,
        &[r#""line":10,"logMessage":"sum {acc}, twice {acc + acc}""#],
    );
    assert_eq!(d.go("continue"), "exit 10");
    assert_eq!(d.wrote[0], "0\n1\n3\n6\n10\n");
    assert_eq!(d.wrote[2], "sum 10, twice 20\n");
}

const FAILS: &str = "fn at(xs: Array<Int64>, i: Int64) -> Int64 {
    let found = xs[i]
    return found
}

fn main() -> Int64 {
    return at([1, 2], 5)
}
";

#[test]
fn a_program_that_fails_stops_where_it_failed() {
    let (_dir, file) = program("debug-fails", FAILS);
    let mut d = Adapter::new(&[]);
    d.start(&file, &[], "");
    let stop = d.stop();
    assert!(
        stop.starts_with("exception (") && stop.ends_with(") at:2 main:7"),
        "{stop}"
    );
    assert!(stop.contains("out of bounds"), "{stop}");
    assert_eq!(d.variables(0), "xs: Array<Int64> = [1, 2]\ni: Int64 = 5\n");
    assert_eq!(d.go("continue"), "exit 1");
}

#[test]
fn a_program_that_never_ends_pauses_and_takes_a_breakpoint() {
    let source = "fn main() -> Int64 {\n    let mut i = 1\n    while i > 0 {\n        i = i % 1000 + 1\n    }\n    return 0\n}\n";
    let (_dir, file) = program("debug-pause", source);
    let mut d = Adapter::new(&[]);
    d.start(&file, &[], "");
    d.get("pause", r#""threadId":1"#);
    let stop = d.stop();
    assert!(stop.starts_with("pause main:"), "{stop}");
    d.get("continue", r#""threadId":1"#);
    assert_eq!(d.points(&file, &["4"]), "4");
    assert_eq!(d.stop(), "breakpoint main:4");
    d.get("disconnect", "");
    assert!(d.child.wait().expect("vyrn ends").success());
}

#[test]
fn a_server_stops_in_the_request_a_breakpoint_is_set_for() {
    let source = r#"import { Request, Response } from "std/http"

let mut hits = 0

fn handle(req: Request) -> Response {
    hits += 1
    return Response { status: 200, contentType: "text/plain", headers: [], body: bytes("hit \{hits}") }
}
"#;
    let (_dir, file) = program("debug-server", source);
    let port = (std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap())
    .port();
    let mut d = Adapter::new(&[]);
    d.start(&file, &[], &format!(r#","args":["--port","{port}"]"#));
    let start = std::time::Instant::now();
    let mut to = loop {
        match std::net::TcpStream::connect(("127.0.0.1", port)) {
            Ok(to) => break to,
            Err(e) => assert!(start.elapsed() < PATIENCE, "the server never listens: {e}"),
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    // The program waits for a request, in no code of its own.
    assert_eq!(d.points(&file, &["7"]), "7");
    write!(
        to,
        "GET / HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    assert_eq!(d.stop(), "breakpoint handle:7");
    assert_eq!(d.variables(1), "hits: Int64 = 1\n");
    d.get("continue", r#""threadId":1"#);
    let mut answer = String::new();
    to.read_to_string(&mut answer).unwrap();
    assert!(answer.ends_with("hit 1"), "{answer}");
}

#[test]
fn a_program_that_does_not_compile_says_why() {
    let (_dir, file) = program(
        "debug-refused",
        "fn main() -> Int64 {\n    return \"x\"\n}\n",
    );
    let mut d = Adapter::new(&[]);
    let program = quoted(&file.to_string_lossy());
    let why = d
        .ask("launch", &format!(r#""program":{program}"#))
        .unwrap_err();
    d.event(&["terminated"]);
    let said = why + &d.wrote[1];
    assert!(
        said.contains("Int64") && said.contains("app.vyrn:2"),
        "{said}"
    );
}

/// A debugged run is the program's run: over every example, stepping through its first
/// lines and reading each variable changes neither the output nor the exit code.
#[test]
#[ignore = "steps through every example; run with --run-ignored"]
fn every_example_runs_the_same_under_the_debugger() {
    const STEPS: usize = 60;
    let fixed = [("VYRN_FIXED_SEED", "1"), ("VYRN_FIXED_TIME", "1000")];
    // Fields a pattern or a copy moved out of a value that is still shown whole.
    const MOVED: [&str; 4] = [
        "anyprotocol",
        "consume_hole_for_break",
        "modify_moved_out",
        "mustuse",
    ];
    let files: Vec<PathBuf> = (std::fs::read_dir(examples_dir()).unwrap())
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "vyrn"))
        // Without its input an example that serves waits for a client.
        .filter(|p| std::fs::read_to_string(p).is_ok_and(|s| s.contains("fn main(")))
        .collect();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let one = |file: &Path| -> Result<bool, String> {
        let [plain, debugged] = [scratch("debug-sweep"), scratch("debug-sweep")];
        let run = (vyrn().arg("run").arg(file).envs(fixed).current_dir(&plain))
            .stdin(Stdio::null())
            .output()
            .unwrap();
        let mut d = Adapter::new(&fixed);
        let path = quoted(&file.to_string_lossy());
        let cwd = quoted(&debugged.to_string_lossy());
        let launch = format!(r#""program":{path},"cwd":{cwd},"stopOnEntry":true"#);
        if d.ask("launch", &launch).is_err() {
            return Ok(false);
        }
        d.get("configurationDone", "");
        let mut stops = 0;
        let code = loop {
            let m = d.event(&["stopped", "exited"]);
            if word(&m, "event") == "exited" {
                break count(m.get("body").unwrap(), "exitCode");
            }
            stops += 1;
            if stops > STEPS {
                d.get("continue", r#""threadId":1"#);
                continue;
            }
            let shown = d.variables(0) + &d.variables(1);
            let stem = file.file_stem().unwrap().to_string_lossy();
            if shown.contains("<unreadable>") && !MOVED.contains(&&*stem) {
                return Err(shown);
            }
            d.get(
                if stops % 4 == 0 { "next" } else { "stepIn" },
                r#""threadId":1"#,
            );
        };
        if d.wrote[0] != String::from_utf8_lossy(&run.stdout) {
            return Err(format!("wrote {:?}", d.wrote[0]));
        }
        match run.status.code().map(i64::from) == Some(code) {
            true => Ok(true),
            false => Err(format!("exit {code}")),
        }
    };
    let wrong = std::sync::Mutex::new(Vec::new());
    let ran = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|s| {
        for _ in 0..std::thread::available_parallelism().map_or(2, |n| n.get().min(8)) {
            s.spawn(|| {
                use std::sync::atomic::Ordering::Relaxed;
                while let Some(file) = files.get(next.fetch_add(1, Relaxed)) {
                    match one(file) {
                        Ok(stepped) => _ = ran.fetch_add(stepped as usize, Relaxed),
                        Err(e) => wrong
                            .lock()
                            .unwrap()
                            .push(format!("{}: {e}", file.display())),
                    }
                }
            });
        }
    });
    let wrong = wrong.into_inner().unwrap();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    assert!(ran.into_inner() > 300);
}
