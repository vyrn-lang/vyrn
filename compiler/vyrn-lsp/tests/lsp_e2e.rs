//! End-to-end tests of the `vyrn-lsp` binary over Content-Length-framed
//! JSON-RPC on its stdin and stdout.

use std::io::{Read, Write};
use std::process::{Command, Stdio};

/// How long `read()` waits for the next server message before failing with a
/// dump of what arrived. A pipe read has no portable timeout, so frames are
/// parsed on a reader thread and handed over a channel. Generous: CI runs
/// debug builds on few cores.
const READ_TIMEOUT_SECS: u64 = 120;

/// A project file that says nothing.
const EMPTY_PROJECT: &str = r#"import type { Project } from "std/project"
Project {}
"#;

struct Message {
    json: serde_json::Value,
}

/// Reads one framed message; `None` on EOF. Runs on the reader thread.
fn read_frame(stdout: &mut impl Read) -> Option<serde_json::Value> {
    let mut headers = Vec::new();
    loop {
        let mut byte = [0u8; 1];
        match stdout.read(&mut byte) {
            Ok(0) => return None,
            Ok(_) => {
                headers.push(byte[0]);
                if headers.ends_with(b"\r\n\r\n") {
                    break;
                }
            }
            Err(_) => return None,
        }
    }
    let header_str = String::from_utf8_lossy(&headers);
    let mut content_length: Option<usize> = None;
    for line in header_str.split("\r\n") {
        if let Some(rest) = line.strip_prefix("Content-Length:") {
            content_length = Some(rest.trim().parse().unwrap());
        }
    }
    let len = content_length.expect("Content-Length header present");
    let mut body = vec![0u8; len];
    stdout.read_exact(&mut body).ok()?;
    Some(serde_json::from_slice(&body).unwrap())
}

/// One line per message for the timeout dump; the URI names which
/// publishDiagnostics arrived.
fn summarize(json: &serde_json::Value) -> String {
    let method = json.get("method").and_then(|m| m.as_str()).unwrap_or("");
    let id = json.get("id").map(|i| i.to_string()).unwrap_or_default();
    let uri = json
        .pointer("/params/uri")
        .and_then(|u| u.as_str())
        .unwrap_or("");
    format!("  id={id} method={method} uri={uri}")
}

struct LspClient {
    child: std::process::Child,
    /// The sender drops on EOF.
    rx: std::sync::mpsc::Receiver<serde_json::Value>,
    /// One-line summaries of everything received, for the timeout dump.
    seen: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
}

impl LspClient {
    /// A server with the generator cache off: a fixture is written and
    /// rewritten under the same paths, and a synthesized module from another
    /// run would answer for the one this run wrote.
    fn spawn() -> std::io::Result<Self> {
        let bin = env!("CARGO_BIN_EXE_vyrn-lsp");
        let mut cmd = Command::new(bin);
        cmd.env("VYRN_NO_GEN_CACHE", "1")
            .env("VYRN_PROFILE_DIR", profile_dir());
        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            // `VYRN_BUILD_PROFILE=1` makes the server print a phase table per
            // analysis; let it through.
            .stderr(if std::env::var("VYRN_BUILD_PROFILE").is_ok() {
                Stdio::inherit()
            } else {
                Stdio::null()
            })
            .spawn()?;
        let mut stdout = child.stdout.take().expect("stdout piped");
        let (tx, rx) = std::sync::mpsc::channel();
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen_w = seen.clone();
        std::thread::spawn(move || {
            while let Some(json) = read_frame(&mut stdout) {
                seen_w.lock().unwrap().push(summarize(&json));
                if tx.send(json).is_err() {
                    break; // client dropped
                }
            }
        });
        Ok(LspClient { child, rx, seen })
    }

    fn send(&mut self, v: &serde_json::Value) {
        let body = serde_json::to_vec(v).unwrap();
        let header = format!("Content-Length: {}\r\n\r\n", body.len());
        let stdin = self.child.stdin.as_mut().expect("stdin open");
        stdin.write_all(header.as_bytes()).unwrap();
        stdin.write_all(&body).unwrap();
        stdin.flush().unwrap();
    }

    /// Returns the next message, or `None` on EOF.
    ///
    /// # Panics
    ///
    /// After `READ_TIMEOUT_SECS`, with a dump of every message received.
    fn read(&mut self) -> Option<Message> {
        match self
            .rx
            .recv_timeout(std::time::Duration::from_secs(READ_TIMEOUT_SECS))
        {
            Ok(json) => Some(Message { json }),
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => None,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                let seen = self.seen.lock().unwrap();
                panic!(
                    "no server message within {READ_TIMEOUT_SECS}s; {} received so far:\n{}",
                    seen.len(),
                    seen.join("\n")
                );
            }
        }
    }

    /// Reads until the response with `id`, skipping everything else.
    fn read_response(&mut self, id: &serde_json::Value) -> serde_json::Value {
        loop {
            let msg = self.read().expect("server closed before responding");
            if msg.json.get("id") == Some(id) {
                let mut json = msg.json;
                // A completion answers a list or an object that holds one.
                if json.pointer("/result/isIncomplete").is_some() {
                    json["result"] = json["result"]["items"].take();
                }
                return json;
            }
        }
    }

    /// Reads until a notification with `method`, skipping everything else.
    fn read_notification(&mut self, method: &str) -> serde_json::Value {
        loop {
            let msg = self.read().expect("server closed before notifying");
            if msg.json.get("method").and_then(|m| m.as_str()) == Some(method) {
                return msg.json;
            }
        }
    }
}

impl Drop for LspClient {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn enum_vyrn() -> String {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/enum.vyrn");
    std::fs::read_to_string(path).expect("examples/enum.vyrn should exist")
}

/// The server only echoes the URI back, so its form need only round-trip.
fn enum_uri() -> &'static str {
    "file:///N:/lang/examples/enum.vyrn"
}

/// Spawns the server, initializes it, asserts the capabilities it advertises,
/// and opens `enum.vyrn`.
fn open_enum() -> LspClient {
    let mut client = LspClient::spawn().expect("spawn vyrn-lsp");

    let init_id = serde_json::json!(1);
    client.send(&serde_json::json!({
        "jsonrpc": "2.0",
        "id": init_id,
        "method": "initialize",
        "params": { "capabilities": {}, "processId": null }
    }));
    let init_resp = client.read_response(&init_id);
    let caps = init_resp
        .get("result")
        .and_then(|r| r.get("capabilities"))
        .expect("capabilities present");
    assert!(caps.get("hoverProvider").is_some(), "hover advertised");
    assert!(
        caps.get("definitionProvider").is_some(),
        "definition advertised"
    );
    assert!(
        caps.get("completionProvider").is_some(),
        "completion advertised"
    );
    assert!(
        caps.get("documentSymbolProvider").is_some(),
        "document symbols advertised"
    );

    client.send(&serde_json::json!({
        "jsonrpc": "2.0",
        "method": "initialized",
        "params": {}
    }));

    client.send(&serde_json::json!({
        "jsonrpc": "2.0",
        "method": "textDocument/didOpen",
        "params": {
            "textDocument": {
                "uri": enum_uri(),
                "languageId": "vyrn",
                "version": 1,
                "text": enum_vyrn()
            }
        }
    }));
    client
}

/// Request ids from 2 up; 1 is `initialize`'s.
struct Ids(u64);
impl Ids {
    fn new() -> Self {
        Ids(1)
    }
    fn next(&mut self) -> serde_json::Value {
        self.0 += 1;
        serde_json::json!(self.0)
    }
}

#[test]
fn hover_definition_completion_on_enum_vyrn() {
    let mut client = open_enum();
    let mut ids = Ids::new();

    // `Circle` at the call site: 1-based line 20, cols 18-23.
    let hover_id = ids.next();
    client.send(&serde_json::json!({
        "jsonrpc": "2.0",
        "id": hover_id,
        "method": "textDocument/hover",
        "params": {
            "textDocument": { "uri": enum_uri() },
            "position": { "line": 19, "character": 17 }
        }
    }));
    let hover_resp = client.read_response(&hover_id);
    let hover = hover_resp.get("result").expect("hover result");
    let value = hover
        .get("contents")
        .and_then(|c| c.get("value"))
        .and_then(|v| v.as_str())
        .expect("hover contents.value");
    assert!(
        value.contains("type Circle = { value: Int64 }"),
        "hover carries the payload: {value}"
    );

    // `area` at the call site: 1-based line 20, cols 13-16.
    let def_id = ids.next();
    client.send(&serde_json::json!({
        "jsonrpc": "2.0",
        "id": def_id,
        "method": "textDocument/definition",
        "params": {
            "textDocument": { "uri": enum_uri() },
            "position": { "line": 19, "character": 12 }
        }
    }));
    let def_resp = client.read_response(&def_id);
    let loc = def_resp.get("result").expect("definition result");
    // `fn area`: 1-based line 11, name cols 4-7.
    let start_line = loc
        .pointer("/range/start/line")
        .and_then(|v| v.as_i64())
        .expect("range.start.line");
    let start_char = loc
        .pointer("/range/start/character")
        .and_then(|v| v.as_i64())
        .expect("range.start.character");
    assert_eq!(
        start_line, 10,
        "definition lands on the fn area declaration line"
    );
    assert_eq!(
        start_char, 3,
        "definition lands on the name column, not the line start"
    );
    assert_eq!(loc.get("uri").and_then(|u| u.as_str()), Some(enum_uri()));

    let comp_id = ids.next();
    client.send(&serde_json::json!({
        "jsonrpc": "2.0",
        "id": comp_id,
        "method": "textDocument/completion",
        "params": {
            "textDocument": { "uri": enum_uri() },
            "position": { "line": 19, "character": 1 }
        }
    }));
    let comp_resp = client.read_response(&comp_id);
    let items = comp_resp
        .get("result")
        .and_then(|r| r.as_array())
        .expect("completion result is a list");
    let labels: Vec<&str> = items
        .iter()
        .filter_map(|i| i.get("label").and_then(|l| l.as_str()))
        .collect();
    for expected in ["Shape", "Circle", "Rect", "Point", "area", "main"] {
        assert!(
            labels.contains(&expected),
            "completion missing {expected}: {labels:?}"
        );
    }
    // The injected built-in `Value` family must not leak into completions.
    for injected in ["Value", "IntVal", "StrVal", "BoolVal"] {
        assert!(
            !labels.contains(&injected),
            "injected {injected} leaked: {labels:?}"
        );
    }

    let shutdown_id = ids.next();
    client.send(&serde_json::json!({
        "jsonrpc": "2.0",
        "id": shutdown_id,
        "method": "shutdown"
    }));
    let _ = client.read_response(&shutdown_id);
    client.send(&serde_json::json!({ "jsonrpc": "2.0", "method": "exit" }));
    let _ = client.child.wait();
}

/// Each symbol carries its 0-based declaration line and LSP `SymbolKind`.
#[test]
fn document_symbol_lists_top_level_declarations() {
    let mut client = open_enum();
    let mut ids = Ids::new();

    let sym_id = ids.next();
    client.send(&serde_json::json!({
        "jsonrpc": "2.0",
        "id": sym_id,
        "method": "textDocument/documentSymbol",
        "params": { "textDocument": { "uri": enum_uri() } }
    }));
    let resp = client.read_response(&sym_id);
    let items = resp
        .get("result")
        .and_then(|r| r.as_array())
        .expect("documentSymbol result is a list");

    // LSP SymbolKind: Method=6, Function=12, Struct=23.
    let mut by_name: std::collections::HashMap<&str, (i64, i64)> = std::collections::HashMap::new();
    for it in items {
        let name = it
            .get("name")
            .and_then(|n| n.as_str())
            .expect("symbol name");
        let line = it
            .pointer("/range/start/line")
            .and_then(|l| l.as_i64())
            .expect("range line");
        let kind = it
            .get("kind")
            .and_then(|k| k.as_i64())
            .expect("symbol kind");
        by_name.insert(name, (line, kind));
    }

    for expected in ["Shape", "Circle", "Rect", "Point", "area", "main"] {
        assert!(
            by_name.contains_key(expected),
            "documentSymbol missing {expected}: {by_name:?}"
        );
    }
    assert_eq!(by_name["Shape"].0, 8, "Shape declared on 0-based line 8");
    assert_eq!(by_name["Circle"].0, 2, "Circle declared on 0-based line 2");
    assert_eq!(by_name["area"].0, 10, "area declared on 0-based line 10");
    assert_eq!(by_name["main"].0, 18, "main declared on 0-based line 18");
    assert_eq!(by_name["Shape"].1, 23, "type → Struct(23)");
    assert_eq!(by_name["Circle"].1, 23, "a case is a type → Struct(23)");
    assert_eq!(by_name["area"].1, 12, "function → Function(12)");
    assert_eq!(by_name["main"].1, 12, "function → Function(12)");

    let shutdown_id = ids.next();
    client.send(&serde_json::json!({ "jsonrpc": "2.0", "id": shutdown_id, "method": "shutdown" }));
    let _ = client.read_response(&shutdown_id);
    client.send(&serde_json::json!({ "jsonrpc": "2.0", "method": "exit" }));
    let _ = client.child.wait();
}

/// A reply with neither `result` nor `error` (what a `Response` with both
/// `None` serializes to) is rejected by VS Code, so `result` must be present.
#[test]
fn hover_off_identifier_returns_null_result() {
    let mut client = open_enum();
    let mut ids = Ids::new();

    // The `fn` keyword of `fn area`: no `TokenInfo` covers it.
    let hover_id = ids.next();
    client.send(&serde_json::json!({
        "jsonrpc": "2.0",
        "id": hover_id,
        "method": "textDocument/hover",
        "params": {
            "textDocument": { "uri": enum_uri() },
            "position": { "line": 11, "character": 0 }
        }
    }));
    let resp = client.read_response(&hover_id);

    assert!(
        resp.get("error").is_none(),
        "no error for an off-identifier hover: {resp}"
    );
    assert!(
        resp.get("result").is_some(),
        "`result` key must be present (not skipped): {resp}"
    );
    assert!(
        resp.get("result").unwrap().is_null(),
        "off-identifier hover result must be null, not {:?}",
        resp.get("result")
    );

    let def_id = ids.next();
    client.send(&serde_json::json!({
        "jsonrpc": "2.0",
        "id": def_id,
        "method": "textDocument/definition",
        "params": {
            "textDocument": { "uri": enum_uri() },
            "position": { "line": 11, "character": 0 }
        }
    }));
    let dresp = client.read_response(&def_id);
    assert!(
        dresp.get("error").is_none(),
        "no error for off-identifier definition: {dresp}"
    );
    assert!(
        dresp.get("result").is_some(),
        "`result` key must be present: {dresp}"
    );
    assert!(
        dresp.get("result").unwrap().is_null(),
        "off-identifier def result must be null"
    );
}

/// Not the whole line, and not a zero-length range at column 0, which VS Code
/// renders on the line's first token.
#[test]
fn non_exhaustive_match_squiggles_the_match_keyword() {
    let mut client = LspClient::spawn().expect("spawn vyrn-lsp");

    let init_id = serde_json::json!(1);
    client.send(&serde_json::json!({
        "jsonrpc": "2.0",
        "id": init_id,
        "method": "initialize",
        "params": { "capabilities": {}, "processId": null }
    }));
    let _ = client.read_response(&init_id);
    client.send(&serde_json::json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }));

    // `match` is at 1-based line 3, cols 13-17.
    let uri = "file:///non/exhaustive.vyrn";
    let src = "\
type A = { value: Int64 } type B = {} type T = A | B;
fn f(x: T) -> Int64 {
    let r = match x {
        A(n) => n,
    };
    return r;
}
fn main() -> Int64 { return 0; }
";
    client.send(&serde_json::json!({
        "jsonrpc": "2.0",
        "method": "textDocument/didOpen",
        "params": {
            "textDocument": { "uri": uri, "languageId": "vyrn", "version": 1, "text": src }
        }
    }));

    let notif = client.read_notification("textDocument/publishDiagnostics");
    let diags = notif
        .pointer("/params/diagnostics")
        .and_then(|d| d.as_array())
        .expect("a publishDiagnostics with the match error");
    assert_eq!(diags.len(), 1, "expected one diagnostic: {diags:?}");
    let d = &diags[0];
    assert!(
        d.get("message")
            .unwrap()
            .as_str()
            .unwrap()
            .contains("missing variant `B`"),
        "match error: {d}"
    );

    let start = d.pointer("/range/start").unwrap();
    let end = d.pointer("/range/end").unwrap();
    let start_line = start.get("line").unwrap().as_i64().unwrap();
    let start_char = start.get("character").unwrap().as_i64().unwrap();
    let end_line = end.get("line").unwrap().as_i64().unwrap();
    let end_char = end.get("character").unwrap().as_i64().unwrap();
    assert_eq!(start_line, 2, "diagnostic on the match line: {d}");
    assert_eq!(end_line, 2, "single-line range: {d}");
    assert_eq!(
        start_char, 12,
        "squiggle starts at the `match` keyword (char 12): {d}"
    );
    assert_eq!(
        end_char, 17,
        "squiggle ends just past `match` (char 17): {d}"
    );
    assert_eq!(
        end_char - start_char,
        5,
        "squiggle covers exactly `match` (5 chars): {d}"
    );
}

/// The prose-pinning fallback in `analyze` would squiggle `Age`, the first
/// backtick-quoted token it finds on the line; the column comes from
/// [`vyrn_frontend::ast::ImplBlock::col`] instead.
#[test]
fn an_impl_head_diagnostic_squiggles_the_impl_keyword() {
    let mut client = LspClient::spawn().expect("spawn vyrn-lsp");

    let init_id = serde_json::json!(1);
    client.send(&serde_json::json!({
        "jsonrpc": "2.0",
        "id": init_id,
        "method": "initialize",
        "params": { "capabilities": {}, "processId": null }
    }));
    let _ = client.read_response(&init_id);
    client.send(&serde_json::json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }));

    // `impl` of an undeclared protocol is refused. The head is at
    // 1-based line 3, cols 1-4.
    let uri = "file:///impl/head.vyrn";
    let src = "\
type Age = { years: Int64 }
protocol Show { fn toString(self) -> String }
impl Nope for Age {
    fn toString(self) -> String { return \"age\" }
}
fn main() -> Int64 { return 0 }
";
    client.send(&serde_json::json!({
        "jsonrpc": "2.0",
        "method": "textDocument/didOpen",
        "params": {
            "textDocument": { "uri": uri, "languageId": "vyrn", "version": 1, "text": src }
        }
    }));

    let notif = client.read_notification("textDocument/publishDiagnostics");
    let diags = notif
        .pointer("/params/diagnostics")
        .and_then(|d| d.as_array())
        .expect("a publishDiagnostics with the impl error");
    let d = diags
        .iter()
        .find(|d| {
            d.get("message")
                .and_then(|m| m.as_str())
                .is_some_and(|m| m.contains("there is no protocol named"))
        })
        .unwrap_or_else(|| panic!("expected the impl-head refusal: {diags:?}"));

    let start = d.pointer("/range/start").unwrap();
    let end = d.pointer("/range/end").unwrap();
    assert_eq!(
        start.get("line").unwrap().as_i64().unwrap(),
        2,
        "diagnostic on the impl line: {d}"
    );
    assert_eq!(
        start.get("character").unwrap().as_i64().unwrap(),
        0,
        "squiggle starts at `impl` (char 0): {d}"
    );
    // A whole-line fallback would end at the line's length, 18.
    assert_eq!(
        end.get("character").unwrap().as_i64().unwrap(),
        4,
        "squiggle covers exactly `impl` (4 chars), not the whole line: {d}"
    );
}

/// A call to a `gen fn` from `main` is refused on the call's line.
#[test]
fn a_gen_fn_call_outside_a_generator_is_refused_at_the_call() {
    let mut client = LspClient::spawn().expect("spawn vyrn-lsp");
    let init_id = serde_json::json!(1);
    client.send(&serde_json::json!({
        "jsonrpc": "2.0",
        "id": init_id,
        "method": "initialize",
        "params": { "capabilities": {}, "processId": null }
    }));
    let _ = client.read_response(&init_id);
    client.send(&serde_json::json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }));
    let uri = "file:///gen/call.vyrn";
    let src = "gen fn g(n: Int64) -> Int64 {
    return n + 1
}

fn main() -> Int64 {
                   print(g(1).toString())
    return 0
}
import { print } from \"std/io\"\n";
    client.send(&serde_json::json!({
        "jsonrpc": "2.0",
        "method": "textDocument/didOpen",
        "params": {
            "textDocument": { "uri": uri, "languageId": "vyrn", "version": 1, "text": src }
        }
    }));
    let notif = client.read_notification("textDocument/publishDiagnostics");
    let diags = notif
        .pointer("/params/diagnostics")
        .and_then(|d| d.as_array())
        .expect("a publishDiagnostics with the gen fn call");
    let d = (diags.iter())
        .find(|d| {
            (d.get("message").and_then(|m| m.as_str())).is_some_and(|m| m.contains("is a `gen fn`"))
        })
        .unwrap_or_else(|| panic!("expected the gen fn call refusal: {diags:?}"));
    let line = d.pointer("/range/start/line").and_then(|l| l.as_i64());
    assert_eq!(line, Some(5), "on the call's line: {d}");
}

/// Offers the receiver type's methods, not the top-level symbols.
#[test]
fn member_completion_after_dot_lists_array_methods() {
    let mut client = LspClient::spawn().expect("spawn vyrn-lsp");
    let init_id = serde_json::json!(1);
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "id": init_id, "method": "initialize",
        "params": { "capabilities": {}, "processId": null }
    }));
    let _ = client.read_response(&init_id);
    client.send(&serde_json::json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }));

    let uri = "file:///member/comp.vyrn";
    let src = "\
fn main() -> Int64 {
    let mut a: Array<Int64> = [];
    a.push(1);
    return a.length;
}
";
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "method": "textDocument/didOpen",
        "params": { "textDocument": { "uri": uri, "languageId": "vyrn", "version": 1, "text": src } }
    }));
    let _ = client.read_notification("textDocument/publishDiagnostics");

    let mut ids = Ids::new();
    let comp_id = ids.next();
    // Right after the dot of `    a.push(1);`: 1-based line 3, col 7.
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "id": comp_id, "method": "textDocument/completion",
        "params": {
            "textDocument": { "uri": uri },
            "position": { "line": 2, "character": 6 }
        }
    }));
    let comp_resp = client.read_response(&comp_id);
    let items = comp_resp
        .get("result")
        .and_then(|r| r.as_array())
        .expect("member-completion result is a list");
    let labels: Vec<&str> = items
        .iter()
        .filter_map(|i| i.get("label").and_then(|l| l.as_str()))
        .collect();
    for expected in ["push", "at", "pop", "length"] {
        assert!(
            labels.contains(&expected),
            "array member {expected} missing: {labels:?}"
        );
    }
    assert!(
        !labels.contains(&"afree"),
        "`afree` was removed: {labels:?}"
    );
    assert!(
        !labels.contains(&"main"),
        "top-level `main` leaked into member completion: {labels:?}"
    );
}

/// An interpolation hole is code: `t.` in `"\{t.name}"` completes the record's
/// fields, hovers as outside a string, and its names are coloured by kind.
#[test]
fn an_interpolation_hole_completes_hovers_and_colours_as_code() {
    let mut client = spawn_client();
    let uri = "file:///member/hole.vyrn";
    let src = "type User = { name: String, age: Int64 }

fn onUserTagged(t: User) -> String {
    return \"tagged \\{t.name} at \\{t.age}\"
}
";
    did_open(&mut client, uri, "vyrn", src);
    let _ = client.read_notification("textDocument/publishDiagnostics");
    let (line, name) = at(src, 4, "name}");
    let labels = completion_labels(&mut client, uri, line, name);
    for expected in ["name", "age"] {
        assert!(
            labels.iter().any(|l| l == expected),
            "{expected} missing: {labels:?}"
        );
    }
    let hover = hover_value(&mut client, uri, line, name).expect("a hover on the field");
    assert!(hover.contains("String"), "{hover}");
    let toks = semantic_tokens_full(&mut client, uri);
    assert_eq!(
        kind_at(&toks, line, name - 2),
        Some("parameter"),
        "{toks:?}"
    );
    assert_eq!(kind_at(&toks, line, name), Some("property"), "{toks:?}");
    let (_, age) = at(src, 4, "age}");
    assert_eq!(kind_at(&toks, line, age), Some("property"), "{toks:?}");
}

/// A fixed-size array cannot grow, so completion offers no `push` on one.
#[test]
fn member_completion_on_a_fixed_size_array_offers_no_growing_method() {
    let mut client = LspClient::spawn().expect("spawn vyrn-lsp");
    let init_id = serde_json::json!(1);
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "id": init_id, "method": "initialize",
        "params": { "capabilities": {}, "processId": null }
    }));
    let _ = client.read_response(&init_id);
    client.send(&serde_json::json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }));
    let uri = "file:///member/fixed.vyrn";
    let src = "\
fn main() -> Int64 {
    let xs = [1, 2]
    let n = xs.length
    return n
}
";
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "method": "textDocument/didOpen",
        "params": { "textDocument": { "uri": uri, "languageId": "vyrn", "version": 1, "text": src } }
    }));
    let _ = client.read_notification("textDocument/publishDiagnostics");
    let labels = completion_labels(&mut client, uri, 2, 15);
    for expected in ["at", "length", "copy"] {
        assert!(
            labels.iter().any(|l| l == expected),
            "{expected} missing: {labels:?}"
        );
    }
    for refused in ["push", "pop", "swapRemove"] {
        assert!(
            !labels.iter().any(|l| l == refused),
            "{refused} offered: {labels:?}"
        );
    }
}

/// Asserts that a user module's `ns.` on `spec` offers each of `offered` and
/// none of `hidden`. `probe` is a public member the line calls.
fn assert_member_completion(spec: &str, probe: &str, offered: &[&str], hidden: &[&str]) {
    let mut client = spawn_client();
    let uri = "file:///member/stdns.vyrn";
    let src = format!(
        "import * as ns from \"{spec}\"
fn main() -> Int64 {{
    let t = ns.{probe}
    return 0
}}
"
    );
    did_open(&mut client, uri, "vyrn", &src);
    let _ = client.read_notification("textDocument/publishDiagnostics");
    let labels = completion_labels(&mut client, uri, 2, 15);
    for expected in offered {
        assert!(
            labels.iter().any(|l| l == expected),
            "{expected} missing: {labels:?}"
        );
    }
    for hidden in hidden {
        assert!(
            !labels.iter().any(|l| l == hidden),
            "{hidden} offered: {labels:?}"
        );
    }
}

/// A user module's `vyx.` offers `std/vyx`'s public API, and neither a
/// private helper nor one exported only to `std/web/pages`.
#[test]
fn member_completion_on_std_vyx_offers_only_its_public_api() {
    assert_member_completion(
        "std/vyx",
        "vyxParseTemplate(\"\")",
        &["components", "vyxParseTemplate", "VyxTemplate"],
        &[
            "vyxPageShape",
            "vyxDataRunner",
            "vyxCompileComponent",
            "vyxSlice",
            "vyxPage",
            "vyxPageClient",
            "vyxLayout",
            "vyxError",
        ],
    );
}

/// A user module's `ui.` offers neither the router glue nor the data runners,
/// which only code `std/web/pages` and `std/vyx` generate imports.
#[test]
fn member_completion_on_std_ui_offers_no_router_glue() {
    assert_member_completion(
        "std/web/pages",
        "query(f)",
        &["pages", "query", "PageError"],
        &[
            "uiWantsData",
            "uiPayload",
            "uiDataMiss",
            "runQuery",
            "runLazy",
        ],
    );
}

/// A builtin function has no declaration, so its hover is its contract.
#[test]
fn hover_on_a_builtin_function_shows_its_contract() {
    let mut client = LspClient::spawn().expect("spawn vyrn-lsp");
    let init_id = serde_json::json!(1);
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "id": init_id, "method": "initialize",
        "params": { "capabilities": {}, "processId": null }
    }));
    let _ = client.read_response(&init_id);
    client.send(&serde_json::json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }));
    let uri = "file:///hover/builtin.vyrn";
    let src = "\
fn main() -> Int64 {
    print(1)
    return 0
}
import { print } from \"std/io\"\n";
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "method": "textDocument/didOpen",
        "params": { "textDocument": { "uri": uri, "languageId": "vyrn", "version": 1, "text": src } }
    }));
    let _ = client.read_notification("textDocument/publishDiagnostics");
    let hover = hover_value(&mut client, uri, 1, 5).expect("a hover on a builtin function");
    assert!(hover.contains("fn print"), "{hover}");
}

/// What a clause says of its own function is refused in the editor as `vyrn check` refuses it,
/// and the hover tells the parts of a clause apart.
#[test]
fn a_clause_about_its_function_is_settled_and_explained() {
    let mut client = LspClient::spawn().expect("spawn vyrn-lsp");
    let init_id = serde_json::json!(1);
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "id": init_id, "method": "initialize",
        "params": { "capabilities": {}, "processId": null }
    }));
    let _ = client.read_response(&init_id);
    client.send(&serde_json::json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }));
    // A clause is settled only in a document with a path, which Windows gives no text without a drive.
    let uri = "file:///C:/hover/promise.vyrn";
    let src = "\
import { Gpu } from \"std/gpu\"
fn mix(a: Int64) -> Int64 where Gpu.runs(mix) && value >= 0 { return if a > 0 { a } else { 0 } }
fn wide(a: Int64) -> Int64 where Gpu.runs(wide) { return Int64(Float64(a)) }
";
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "method": "textDocument/didOpen",
        "params": { "textDocument": { "uri": uri, "languageId": "vyrn", "version": 1, "text": src } }
    }));
    let said = client
        .read_notification("textDocument/publishDiagnostics")
        .to_string();
    assert!(said.contains("`wide` breaks its `where` clause"), "{said}");
    assert!(
        said.contains("a `Float64`, which no kernel holds"),
        "{said}"
    );
    assert!(!said.contains("`mix` breaks"), "{said}");
    let hover = hover_value(&mut client, uri, 1, 4).expect("a hover on the function");
    assert!(
        hover.contains("where Gpu.runs(mix) where value >= 0"),
        "{hover}"
    );
    assert!(
        hover.contains("`Gpu.runs(mix)` is about `mix` itself."),
        "{hover}"
    );
    assert!(
        hover.contains("`value >= 0` is about the result."),
        "{hover}"
    );
}

/// A lens says where a function runs in the file that hands it to a device, and in a module whose
/// importer does. A translator that names no machine is named itself.
#[test]
fn a_lens_says_where_a_function_runs() {
    let dir = std::env::temp_dir().join(format!("vyrn-lsp-places-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("vyrn.von"), EMPTY_PROJECT).unwrap();
    let kernels = "\
fn half(x: Float32) -> Float32 { return x * 0.5 }
export fn weigh(i: Int64) -> Float32 { return half(Float32(i)) }
export fn both(i: Int64) -> Int64 { return i + 1 }
export fn turned(i: Int64) -> Int64 { return i * 3 }
export fn plain(i: Int64) -> Int64 { return i }
";
    let main = "\
import { print } from \"std/io\"
import { Gpu } from \"std/gpu\"
import { Kernels } from \"std/gpu/kernels\"
import { weigh, both, turned, plain } from \"./kernels\"
fn square(i: Int64) -> Int64 { return i * i }
fn main() -> Int64 {
    let Some(gpu) = Gpu.open<Float32>() else { return 1 }
    let k = both(plain(2))
    let a = await gpu.fill(4, weigh)
    let b = await gpu.fill(4, both)
    let c = await gpu.fill(4, i -> square(i) + k)
    let mut out: Array<Int64> = [0, 0, 0, 0]
    await parallel i in gpu.lanes(4) {
        out[i] = turned(i)
    }
    print(\"\\{a[0]} \\{b[0]} \\{c[0]} \\{out[0]}\")
    return 0
}
";
    let own = "\
import { CheckedCode, Translation, translated, translation } from \"std/generator/checked-code\"
import { print } from \"std/io\"
fn work(n: Int64) -> Int64 { return n + n }
export gen fn machine(code: CheckedCode) -> Translation { return translation([]) }
fn main() -> Int64 {
    print(\"\\{translated(work, machine).length}\")
    return 0
}
";
    for (name, text) in [("kernels", kernels), ("main", main), ("own", own)] {
        std::fs::write(dir.join(format!("{name}.vyrn")), text).unwrap();
    }
    let lenses = |name: &str, text: &str| {
        let (mut client, uri) = open_for_cost(&dir.join(format!("{name}.vyrn")), text);
        let at = serde_json::json!({ "textDocument": { "uri": uri } });
        client.send(&serde_json::json!({
            "jsonrpc": "2.0", "id": 92, "method": "vyrn/costLenses", "params": at
        }));
        let found = client.read_response(&serde_json::json!(92));
        let said = (found["result"].as_array().expect("lenses").iter()).filter_map(|l| {
            let (line, col) = (l["line"].as_u64()? as u32, l["col"].as_u64()? as u32);
            let why = l["tooltip"].as_str()?;
            // The hover of the name the lens points at says the same.
            let hover = hover_value(&mut client, &uri, line, col).unwrap_or_default();
            assert!(hover.ends_with(why), "{hover}");
            Some(format!("{} {} | {why}", line + 1, l["title"].as_str()?))
        });
        said.collect::<Vec<_>>()
    };
    assert_eq!(
        lenses("kernels", kernels),
        [
            "1 GPU | Runs on the GPU: called by `weigh`. Needs `Float32`.",
            "2 GPU | Runs on the GPU: as `f` of `Gpu.fill`. Needs `Float32`.",
            "3 GPU, CPU | Runs on the GPU and the CPU: as `f` of `Gpu.fill`, called by `main`.",
            "4 GPU | Runs on the GPU: called by a loop of `main`.",
        ]
    );
    assert_eq!(
        lenses("main", main),
        ["5 GPU | Runs on the GPU: called by a lambda of `main`."]
    );
    assert_eq!(
        lenses("own", own),
        ["3 machine | Runs on the target of `machine`."]
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// A type's own function is offered and shown where it is called on the type
/// with its arguments, in a file and in a document that has none yet.
#[test]
fn a_function_of_an_applied_type_completes_and_hovers() {
    let mut client = LspClient::spawn().expect("spawn vyrn-lsp");
    let init_id = serde_json::json!(1);
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "id": init_id, "method": "initialize",
        "params": { "capabilities": {}, "processId": null }
    }));
    let _ = client.read_response(&init_id);
    client.send(&serde_json::json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }));
    let src = "\
type Row<T, N: UInt32> = { items: Array<T, N> }
impl<T, N: UInt32> Row<T, N> { fn width() -> Int64 { return Int64(N) } }
fn main() -> Int64 {
    return Row<Int64, 4>.width()
}
";
    for uri in ["file:///hover/applied.vyrn", "untitled:applied.vyrn"] {
        client.send(&serde_json::json!({
            "jsonrpc": "2.0", "method": "textDocument/didOpen",
            "params": { "textDocument": { "uri": uri, "languageId": "vyrn", "version": 1, "text": src } }
        }));
        let _ = client.read_notification("textDocument/publishDiagnostics");
        let hover = hover_value(&mut client, uri, 3, 27);
        let labels = completion_labels(&mut client, uri, 3, 25);
        assert!(
            hover.as_deref().is_some_and(|h| h.contains("width")),
            "{uri}: {hover:?} {labels:?}"
        );
        assert!(labels.iter().any(|l| l == "width"), "{uri}: {labels:?}");
        let id = serde_json::json!(format!("d{uri}"));
        client.send(&serde_json::json!({
            "jsonrpc": "2.0", "id": id, "method": "textDocument/definition",
            "params": { "textDocument": { "uri": uri }, "position": { "line": 3, "character": 27 } }
        }));
        let at = client.read_response(&id);
        assert_eq!(at["result"]["uri"], uri, "{at}");
        assert_eq!(at["result"]["range"]["start"]["line"], 1, "{at}");
    }
}

/// A memberless impl shows the members its protocol's derivation wrote.
#[test]
fn hover_on_a_derived_impl_shows_its_members() {
    let mut client = LspClient::spawn().expect("spawn vyrn-lsp");
    let init_id = serde_json::json!(1);
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "id": init_id, "method": "initialize",
        "params": { "capabilities": {}, "processId": null }
    }));
    let _ = client.read_response(&init_id);
    client.send(&serde_json::json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }));
    let uri = "file:///hover/derived.vyrn";
    let src = "\
type Point = { x: Int64, y: Int64 }
impl Eq for Point {}
fn main() -> Int64 {
    return 0
}\n";
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "method": "textDocument/didOpen",
        "params": { "textDocument": { "uri": uri, "languageId": "vyrn", "version": 1, "text": src } }
    }));
    let _ = client.read_notification("textDocument/publishDiagnostics");
    let hover = hover_value(&mut client, uri, 1, 2).expect("a hover on a derived impl");
    assert!(
        hover.contains("let acc1: Bool = self.x == other.x"),
        "{hover}"
    );
    assert!(hover.contains("if !acc1 {"), "{hover}");
}

/// A program's own type of a prelude type's name is the one the editor shows,
/// and it raises no diagnostic.
#[test]
fn hover_on_a_type_named_like_the_preludes_shows_the_programs() {
    let mut client = LspClient::spawn().expect("spawn vyrn-lsp");
    let init_id = serde_json::json!(1);
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "id": init_id, "method": "initialize",
        "params": { "capabilities": {}, "processId": null }
    }));
    let _ = client.read_response(&init_id);
    client.send(&serde_json::json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }));
    let uri = "file:///hover/ownvalid.vyrn";
    let src = "\
type Valid = { why: String }
fn main() -> Int64 {
    let v = Valid { why: \"x\" }
    return v.why.byteLength
}\n";
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "method": "textDocument/didOpen",
        "params": { "textDocument": { "uri": uri, "languageId": "vyrn", "version": 1, "text": src } }
    }));
    let told = client.read_notification("textDocument/publishDiagnostics");
    let told = told["params"]["diagnostics"].clone();
    assert_eq!(told, serde_json::json!([]));
    let hover = hover_value(&mut client, uri, 2, 13).expect("a hover on the record built");
    assert!(hover.contains("why: String"), "{hover}");
    assert!(!hover.contains("__from"), "{hover}");
    let hover = hover_value(&mut client, uri, 2, 8).expect("a hover on the binding");
    assert!(hover.contains("v: Valid"), "{hover}");
    assert!(!hover.contains("__from"), "{hover}");
}

/// A hover on a store whose clause holds only under a bound the key does not
/// meet names the missing impl.
#[test]
fn hover_on_a_store_names_the_impl_its_clause_lacks() {
    let mut client = LspClient::spawn().expect("spawn vyrn-lsp");
    let init_id = serde_json::json!(1);
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "id": init_id, "method": "initialize",
        "params": { "capabilities": {}, "processId": null }
    }));
    let _ = client.read_response(&init_id);
    client.send(&serde_json::json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }));
    let uri = "file:///hover/unstated.vyrn";
    let src = "\
type Name = { text: String }
impl Eq for Name {
    fn eq(self, other: Name) -> Bool { return true }
}
impl Hashable for Name {
    fn hash(self) -> UInt64 { return 0 }
}
fn main() -> Int64 {
    let mut ages: Map<Name, Int64> = [:]
    ages[Name { text: \"Ada\" }] = 36
    return 0
}\n";
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "method": "textDocument/didOpen",
        "params": { "textDocument": { "uri": uri, "languageId": "vyrn", "version": 1, "text": src } }
    }));
    let _ = client.read_notification("textDocument/publishDiagnostics");
    let hover = hover_value(&mut client, uri, 9, 6).expect("a hover on the store");
    assert!(
        hover.contains("`Map.atSet(..)` states no clause: it holds only where `Name: LawfulHash`"),
        "{hover}"
    );
}

/// The hover's `modify` is the only place that says `t.record(..)` mutates `t`.
#[test]
fn member_completion_and_hover_show_a_modify_self_receiver() {
    let mut client = LspClient::spawn().expect("spawn vyrn-lsp");
    let init_id = serde_json::json!(1);
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "id": init_id, "method": "initialize",
        "params": { "capabilities": {}, "processId": null }
    }));
    let _ = client.read_response(&init_id);
    client.send(&serde_json::json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }));

    let uri = "file:///member/recv.vyrn";
    let src = "\
type Tally = { running: Int64 }
protocol Counting {
    fn record(modify self, n: Int64) -> Unit
}
impl Counting for Tally {
    fn record(modify self, n: Int64) -> Unit { self.running = self.running + n }
}
fn main() -> Int64 {
    let mut t = Tally { running: 0 }
    t.record(2)
    return t.running
}
";
    did_open(&mut client, uri, "vyrn", src);
    let _ = client.read_notification("textDocument/publishDiagnostics");

    let (line, ch) = pos_after(src, "    t.");
    let labels = completion_labels(&mut client, uri, line, ch);
    assert!(
        labels.contains(&"record".to_string()),
        "method missing: {labels:?}"
    );

    // The protocol's declaration of `record`.
    let (hline, hch) = pos_after(src, "    fn r");
    let hover = hover_value(&mut client, uri, hline, hch).expect("hover on the declaration");
    assert!(
        hover.contains("fn record(modify self, n: Int64)"),
        "hover hides the receiver's capability: {hover}"
    );
}

/// A parameter's `where` clause is part of the call's contract, so hover
/// shows it.
#[test]
fn hover_shows_a_parameter_clause() {
    let mut client = LspClient::spawn().expect("spawn vyrn-lsp");
    let init_id = serde_json::json!(1);
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "id": init_id, "method": "initialize",
        "params": { "capabilities": {}, "processId": null }
    }));
    let _ = client.read_response(&init_id);
    client.send(&serde_json::json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }));

    let uri = "file:///clause/at.vyrn";
    let src = "\
fn at(b: Array<Int64>, i: Int64 where value >= 0 && value < b.length) -> Int64 {
    return b[i]
}
fn main() -> Int64 {
    let b: Array<Int64> = [1, 2]
    return at(b, 1)
}
";
    did_open(&mut client, uri, "vyrn", src);
    let _ = client.read_notification("textDocument/publishDiagnostics");

    let (line, ch) = pos_after(src, "    return a");
    let hover = hover_value(&mut client, uri, line, ch).expect("hover on the call");
    assert!(
        hover.contains("i: Int64 where value >= 0 && value < b.length"),
        "hover hides the clause: {hover}"
    );
}

/// A refinement's `value` holds the base type: its members complete and hover
/// as a `String` binding's do.
#[test]
fn a_refined_value_completes_and_hovers_as_its_base() {
    let mut client = spawn_client();
    let uri = "file:///refined/title.vyrn";
    let src = "export type Title = String where value.byteLength >= 1\n";
    did_open(&mut client, uri, "vyrn", src);
    let _ = client.read_notification("textDocument/publishDiagnostics");
    let (l, c) = pos_after(src, "value.");
    let labels = completion_labels(&mut client, uri, l, c);
    assert!(labels.iter().any(|x| x == "byteLength"), "{labels:?}");
    let member = hover_value(&mut client, uri, l, c + 1).unwrap_or_default();
    assert!(member.contains("byteLength: Int64"), "{member}");
    let (l, c) = pos_after(src, "where va");
    let value = hover_value(&mut client, uri, l, c).unwrap_or_default();
    assert!(value.contains("value: String"), "{value}");
}

/// Inside a string literal whose expected type is a finite string type, the
/// type's whole language is offered, not the top-level symbols.
#[test]
fn string_literal_completion_offers_finite_keys() {
    let mut client = LspClient::spawn().expect("spawn vyrn-lsp");
    let init_id = serde_json::json!(1);
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "id": init_id, "method": "initialize",
        "params": { "capabilities": {}, "processId": null }
    }));
    let _ = client.read_response(&init_id);
    client.send(&serde_json::json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }));

    let uri = "file:///finite/keys.vyrn";
    let src = "\
type TransKey = String where value =~ \"nav\\\\.(home|about)\\\\.label\"
fn t(key: TransKey) -> Int64 { return 0 }
fn main() -> Int64 {
    return t(\"\")
}
";
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "method": "textDocument/didOpen",
        "params": { "textDocument": { "uri": uri, "languageId": "vyrn", "version": 1, "text": src } }
    }));
    let _ = client.read_notification("textDocument/publishDiagnostics");

    let mut ids = Ids::new();
    let comp_id = ids.next();
    // Between the quotes of `    return t("")`: 1-based line 4, col 15.
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "id": comp_id, "method": "textDocument/completion",
        "params": {
            "textDocument": { "uri": uri },
            "position": { "line": 3, "character": 14 }
        }
    }));
    let comp_resp = client.read_response(&comp_id);
    let items = comp_resp
        .get("result")
        .and_then(|r| r.as_array())
        .expect("string-literal completion result is a list");
    let labels: Vec<&str> = items
        .iter()
        .filter_map(|i| i.get("label").and_then(|l| l.as_str()))
        .collect();
    assert!(
        labels.contains(&"nav.home.label"),
        "missing key: {labels:?}"
    );
    assert!(
        labels.contains(&"nav.about.label"),
        "missing key: {labels:?}"
    );
    assert!(
        !labels.contains(&"main"),
        "top-level `main` leaked: {labels:?}"
    );
}

/// An import of a sibling file is clean and navigable; an import of a missing
/// module is a diagnostic.
#[test]
fn imports_resolve_across_files() {
    let dir = std::env::temp_dir().join(format!("vyrn-lsp-e2e-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("lib.vyrn"),
        "export fn double(x: Int64) -> Int64 {\n    return x * 2\n}\n",
    )
    .unwrap();
    let root_path = dir.join("main.vyrn");
    let root_text =
        "import { double } from \"./lib\"\n\nfn main() -> Int64 {\n    return double(21)\n}\n";
    std::fs::write(&root_path, root_text).unwrap();
    let uri = format!("file:///{}", root_path.to_string_lossy().replace('\\', "/"));

    let mut client = LspClient::spawn().expect("spawn vyrn-lsp");
    let init_id = serde_json::json!(1);
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "id": init_id, "method": "initialize",
        "params": { "capabilities": {}, "processId": null }
    }));
    let _ = client.read_response(&init_id);
    client.send(&serde_json::json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }));

    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "method": "textDocument/didOpen",
        "params": { "textDocument": {
            "uri": uri.clone(), "languageId": "vyrn", "version": 1, "text": root_text
        } }
    }));
    let notif = client.read_notification("textDocument/publishDiagnostics");
    let diags = notif["params"]["diagnostics"].as_array().unwrap();
    assert!(
        diags.is_empty(),
        "import resolved via loader, expected no diagnostics: {diags:?}"
    );

    // Inside `double` of `    return double(21)`.
    let def_id = serde_json::json!(2);
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "id": def_id, "method": "textDocument/definition",
        "params": {
            "textDocument": { "uri": uri.clone() },
            "position": { "line": 3, "character": 12 }
        }
    }));
    let resp = client.read_response(&def_id);
    let loc = &resp["result"];
    let target = loc["uri"].as_str().expect("definition returns a Location");
    assert!(
        target.ends_with("lib.vyrn"),
        "definition jumps into the imported file: {target}"
    );
    assert_eq!(
        loc["range"]["start"]["line"], 0,
        "lands on `export fn double`"
    );

    let hover_id = serde_json::json!(3);
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "id": hover_id, "method": "textDocument/hover",
        "params": {
            "textDocument": { "uri": uri.clone() },
            "position": { "line": 3, "character": 12 }
        }
    }));
    let resp = client.read_response(&hover_id);
    let hover = resp["result"]["contents"]["value"]
        .as_str()
        .expect("hover has content");
    assert!(
        hover.contains("double"),
        "hover shows the imported signature: {hover}"
    );

    let bad_text = root_text.replace("./lib", "./gone");
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "method": "textDocument/didChange",
        "params": {
            "textDocument": { "uri": uri, "version": 2 },
            "contentChanges": [ { "text": bad_text } ]
        }
    }));
    let notif = client.read_notification("textDocument/publishDiagnostics");
    let diags = notif["params"]["diagnostics"].as_array().unwrap();
    assert!(
        !diags.is_empty(),
        "unresolvable import must produce a diagnostic"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

/// The open file is the root: its own `test` blocks are checked, and an
/// imported module's are not parsed.
#[test]
fn only_the_open_files_tests_are_checked() {
    let dir = std::env::temp_dir().join(format!("vyrn-lsp-tests-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let lib = "export fn two() -> Int64 { return 2 }\n\
               test \"ill-typed\" { let x: Int64 = \"two\" }\n";
    let main = "import { two } from \"./lib\"\nfn main() -> Int64 { return two() }\n";
    std::fs::write(dir.join("lib.vyrn"), lib).unwrap();
    std::fs::write(dir.join("main.vyrn"), main).unwrap();
    let mut client = spawn_client();

    did_open(&mut client, &file_uri(&dir.join("main.vyrn")), "vyrn", main);
    let note = read_diags_for(&mut client, "main.vyrn");
    assert_eq!(note["params"]["diagnostics"], serde_json::json!([]));

    did_open(&mut client, &file_uri(&dir.join("lib.vyrn")), "vyrn", lib);
    let said = read_diags_for(&mut client, "lib.vyrn")["params"]["diagnostics"].to_string();
    assert!(
        said.contains("declared Int64 but initializer is String"),
        "{said}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// The editor formats by the rules of the file's project.
#[test]
fn document_formatting_reads_the_rules_of_the_project() {
    let dir = std::env::temp_dir().join(format!("vyrn-lsp-rules-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("vyrn.von"),
        r#"import type { Project } from "std/project"
Project { format: Format { indent: 2 } }
"#,
    )
    .unwrap();
    let file = dir.join("a.vyrn");
    let src = "fn main() -> Int64 {\n    return 0\n}\n";
    std::fs::write(&file, src).unwrap();
    let uri = lsp_types::Url::from_file_path(&file).unwrap().to_string();

    let mut client = LspClient::spawn().expect("spawn vyrn-lsp");
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "id": 1, "method": "initialize",
        "params": { "capabilities": {}, "processId": null }
    }));
    client.read_response(&serde_json::json!(1));
    client.send(&serde_json::json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }));
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "method": "textDocument/didOpen",
        "params": { "textDocument": { "uri": uri, "languageId": "vyrn", "version": 1, "text": src } }
    }));
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "id": 2, "method": "textDocument/formatting",
        "params": { "textDocument": { "uri": uri }, "options": { "tabSize": 4, "insertSpaces": true } }
    }));
    let resp = client.read_response(&serde_json::json!(2));
    assert_eq!(
        resp.pointer("/result/0/newText").and_then(|t| t.as_str()),
        Some(src.replace("    ", "  ").as_str()),
        "{resp}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// One full-range `TextEdit` holding the canonical form.
#[test]
fn document_formatting_returns_canonical_edit() {
    let mut client = LspClient::spawn().expect("spawn vyrn-lsp");
    let init_id = serde_json::json!(1);
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "id": init_id, "method": "initialize",
        "params": { "capabilities": {}, "processId": null }
    }));
    let init_resp = client.read_response(&init_id);
    assert!(
        init_resp
            .pointer("/result/capabilities/documentFormattingProvider")
            .is_some(),
        "documentFormatting advertised: {init_resp}"
    );
    client.send(&serde_json::json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }));

    let uri = "file:///fmt/messy.vyrn";
    let src = "fn main()->Int64{\nlet  x=1+2*3;\nreturn x;\n}\n";
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "method": "textDocument/didOpen",
        "params": { "textDocument": { "uri": uri, "languageId": "vyrn", "version": 1, "text": src } }
    }));
    let _ = client.read_notification("textDocument/publishDiagnostics");

    let mut ids = Ids::new();
    let fmt_id = ids.next();
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "id": fmt_id, "method": "textDocument/formatting",
        "params": {
            "textDocument": { "uri": uri },
            "options": { "tabSize": 4, "insertSpaces": true }
        }
    }));
    let resp = client.read_response(&fmt_id);
    let edits = resp
        .get("result")
        .and_then(|r| r.as_array())
        .expect("formatting returns edits");
    assert_eq!(edits.len(), 1, "one whole-document edit: {resp}");
    let new_text = edits[0]
        .get("newText")
        .and_then(|t| t.as_str())
        .expect("newText");
    assert_eq!(
        new_text, "fn main() -> Int64 {\n    let x = 1 + 2 * 3\n    return x\n}\n",
        "formatting yields the canonical form"
    );

    // A document that fails to lex gets no edit, so a mid-edit buffer is never
    // corrupted.
    let bad_uri = "file:///fmt/broken.vyrn";
    let bad_src = "fn main() -> Int64 { let s = \"unterminated }\n";
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "method": "textDocument/didOpen",
        "params": { "textDocument": { "uri": bad_uri, "languageId": "vyrn", "version": 1, "text": bad_src } }
    }));
    let _ = client.read_notification("textDocument/publishDiagnostics");
    let bad_id = ids.next();
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "id": bad_id, "method": "textDocument/formatting",
        "params": { "textDocument": { "uri": bad_uri }, "options": { "tabSize": 4, "insertSpaces": true } }
    }));
    let bad_resp = client.read_response(&bad_id);
    assert!(
        bad_resp.get("error").is_none(),
        "no error for an unlexable buffer: {bad_resp}"
    );
    assert!(
        bad_resp.get("result").is_some(),
        "`result` key present (not skipped): {bad_resp}"
    );
    assert!(
        bad_resp["result"].is_null(),
        "unlexable buffer formats to null (no edit)"
    );
}

// The origin-map tests write a fixture project to a scratch dir; the
// server finds `std/` by walking up from its own binary.

use std::sync::atomic::{AtomicUsize, Ordering};
static SCRATCH_COUNTER: AtomicUsize = AtomicUsize::new(0);

fn file_uri(path: &std::path::Path) -> String {
    let s = path.to_string_lossy().replace('\\', "/");
    if s.starts_with('/') {
        format!("file://{s}")
    } else {
        format!("file:///{s}")
    }
}

/// The URI VS Code sends for `path`: on Windows the drive letter is lower case
/// and its colon is escaped (`file:///n%3A/...`).
fn client_uri(path: &std::path::Path) -> String {
    let uri = file_uri(path);
    match uri.strip_prefix("file:///").map(str::as_bytes) {
        Some([d, b':', ..]) if d.is_ascii_alphabetic() => {
            format!(
                "file:///{}%3A{}",
                (*d as char).to_ascii_lowercase(),
                &uri[10..]
            )
        }
        _ => uri,
    }
}

const VYX_APP: &str = "import { components } from \"std/vyx\"\n\
    import { widget } from components(\"./comp\")\n\
    fn main() -> Int64 { return 0 }\n";

/// Mistypes `title` as `titel`: a type error at line 6, column 8 of the `.vyx`
/// (`<li>{{ ` is 7 chars).
const VYX_TYPE_ERROR: &str = "<script>\n\
    type Row = { title: String }\n\
    props { item: Row }\n\
    </script>\n\
    <template>\n\
    <li>{{ item.titel }}</li>\n\
    </template>\n";

/// Well-typed, for requests where the module must link cleanly.
const VYX_OK: &str = "<script>\n\
    type Row = { title: String }\n\
    props { item: Row }\n\
    </script>\n\
    <template>\n\
    <li>{{ item.title }}</li>\n\
    </template>\n";

fn vyx_scratch(tag: &str, vyx_body: &str) -> std::path::PathBuf {
    let n = SCRATCH_COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("vyrn_lsp_vyx_{tag}_{}_{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("comp")).unwrap();
    std::fs::write(dir.join("comp/Widget.vyx"), vyx_body).unwrap();
    std::fs::write(dir.join("app.vyrn"), VYX_APP).unwrap();
    dir
}

/// A generator imported alone leaves its module out of the program, and the
/// editor still reads the name's declaration from that module.
#[test]
fn a_left_out_generator_module_answers_hover_and_definition() {
    let dir = vyx_scratch("left_out", VYX_OK);
    let uri = file_uri(&dir.join("app.vyrn"));
    let mut client = spawn_client();
    did_open(&mut client, &uri, "vyrn", VYX_APP);
    let at = serde_json::json!({ "textDocument": { "uri": uri }, "position": { "line": 0, "character": 12 } });
    let ask = |client: &mut LspClient, id: i64, method: &str| {
        let id = serde_json::json!(id);
        client.send(
            &serde_json::json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": at }),
        );
        client.read_response(&id)
    };
    let hover = ask(&mut client, 2, "textDocument/hover");
    assert!(
        hover
            .to_string()
            .contains("fn components(dir: String, kit: String = "),
        "{hover}"
    );
    let definition = ask(&mut client, 3, "textDocument/definition");
    assert!(
        definition.to_string().contains("std/vyx.vyrn"),
        "{definition}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

fn spawn_client() -> LspClient {
    handshake(LspClient::spawn().expect("spawn vyrn-lsp"))
}

fn handshake(client: LspClient) -> LspClient {
    handshake_with(client, serde_json::json!({}))
}

/// [`handshake`] with `options` as the client's initialization options.
fn handshake_with(mut client: LspClient, options: serde_json::Value) -> LspClient {
    let init_id = serde_json::json!(1);
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "id": init_id, "method": "initialize",
        "params": { "capabilities": {}, "processId": null, "initializationOptions": options }
    }));
    let _ = client.read_response(&init_id);
    client.send(&serde_json::json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }));
    client
}

fn did_open(client: &mut LspClient, uri: &str, lang: &str, text: &str) {
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "method": "textDocument/didOpen",
        "params": { "textDocument": { "uri": uri, "languageId": lang, "version": 1, "text": text } }
    }));
}

/// Reads until a publishDiagnostics whose URI contains `needle`.
fn read_diags_for(client: &mut LspClient, needle: &str) -> serde_json::Value {
    loop {
        let msg = client.read().expect("server closed before publishing");
        if msg.json.get("method").and_then(|m| m.as_str())
            == Some("textDocument/publishDiagnostics")
        {
            let uri = msg
                .json
                .pointer("/params/uri")
                .and_then(|u| u.as_str())
                .unwrap_or("");
            if uri.contains(needle) {
                return msg.json;
            }
        }
    }
}

/// At the `.vyx` line and column, not against the synthesized module.
#[test]
fn vyx_type_error_publishes_into_the_vyx_buffer() {
    let dir = vyx_scratch("diag", VYX_TYPE_ERROR);
    let mut client = spawn_client();
    did_open(
        &mut client,
        &file_uri(&dir.join("app.vyrn")),
        "vyrn",
        VYX_APP,
    );

    let note = read_diags_for(&mut client, "Widget.vyx");
    let diags = note
        .pointer("/params/diagnostics")
        .and_then(|d| d.as_array())
        .expect("diags array");
    assert!(
        !diags.is_empty(),
        "the .vyx buffer carries the remapped error: {note}"
    );
    let d0 = &diags[0];
    let msg = d0.get("message").and_then(|m| m.as_str()).unwrap_or("");
    assert!(msg.contains("titel"), "carries the checker message: {msg}");
    assert_eq!(
        d0.pointer("/range/start/line").and_then(|l| l.as_i64()),
        Some(5),
        "line: {note}"
    );
    assert_eq!(
        d0.pointer("/range/start/character")
            .and_then(|c| c.as_i64()),
        Some(7),
        "col: {note}"
    );
}

/// Mistypes `title` as `titel` in a dynamic attribute, which the emitter hoists
/// onto its own `let` line with a `codeAt` origin.
const VYX_ATTR_BAD: &str = "<script>\n\
    type Row = { title: String }\n\
    props { item: Row }\n\
    </script>\n\
    <template>\n\
    <a :href=\"item.titel\">x</a>\n\
    </template>\n";

/// `<a :href="` is 10 chars, so `item.titel` starts at line 6, column 11.
#[test]
fn vyx_dyn_attr_check_error_maps_column_exact() {
    let dir = vyx_scratch("attr", VYX_ATTR_BAD);
    let mut client = spawn_client();
    did_open(
        &mut client,
        &file_uri(&dir.join("app.vyrn")),
        "vyrn",
        VYX_APP,
    );

    let note = read_nonempty_diags_for(&mut client, "Widget.vyx");
    let diags = note
        .pointer("/params/diagnostics")
        .and_then(|d| d.as_array())
        .expect("diags array");
    let d0 = &diags[0];
    let msg = d0.get("message").and_then(|m| m.as_str()).unwrap_or("");
    assert!(msg.contains("titel"), "carries the checker message: {msg}");
    assert!(
        msg.contains("in generated code"),
        "keeps the generated breadcrumb: {msg}"
    );
    assert_eq!(
        d0.pointer("/range/start/line").and_then(|l| l.as_i64()),
        Some(5),
        "line: {note}"
    );
    assert_eq!(
        d0.pointer("/range/start/character")
            .and_then(|c| c.as_i64()),
        Some(10),
        "col: {note}"
    );
}

/// A stray `\` in a template expression: the lexer rejects it, so the
/// synthesized module never parses.
const VYX_LEX_ERROR: &str = "<script>\n\
    type Row = { title: String }\n\
    props { item: Row }\n\
    </script>\n\
    <template>\n\
    <li>{{ item.title\\ }}</li>\n\
    </template>\n";

/// Like [`read_diags_for`], but skips empty publishes: a clean file is
/// republished every analysis so a fixed error clears.
fn read_nonempty_diags_for(client: &mut LspClient, needle: &str) -> serde_json::Value {
    loop {
        let note = read_diags_for(client, needle);
        let n = note
            .pointer("/params/diagnostics")
            .and_then(|d| d.as_array())
            .map(|a| a.len())
            .unwrap_or(0);
        if n > 0 {
            return note;
        }
    }
}

/// At the expression's line and column, with the generated location kept in
/// the message.
#[test]
fn vyx_lex_error_publishes_into_the_vyx_buffer() {
    let dir = vyx_scratch("lex", VYX_LEX_ERROR);
    let mut client = spawn_client();
    did_open(
        &mut client,
        &file_uri(&dir.join("app.vyrn")),
        "vyrn",
        VYX_APP,
    );

    let note = read_nonempty_diags_for(&mut client, "Widget.vyx");
    let diags = note
        .pointer("/params/diagnostics")
        .and_then(|d| d.as_array())
        .expect("diags array");
    let d0 = &diags[0];
    let msg = d0.get("message").and_then(|m| m.as_str()).unwrap_or("");
    assert!(
        msg.contains("unexpected character"),
        "carries the lexer message: {msg}"
    );
    assert!(
        msg.contains("in generated code"),
        "keeps the generated breadcrumb: {msg}"
    );
    assert_eq!(
        d0.pointer("/range/start/line").and_then(|l| l.as_i64()),
        Some(5),
        "line: {note}"
    );
    assert_eq!(
        d0.pointer("/range/start/character")
            .and_then(|c| c.as_i64()),
        Some(7),
        "col: {note}"
    );
}

const ROUTES_APP: &str = "import { pages } from \"std/web/pages\"\n\
    import { route } from pages(\"./routes\")\n\
    fn handle(req: Request) -> Response { return route(req) }\n\
        import { Request, Response } from \"std/http\"\n";

/// Writes `app` as `app.vyrn` and each `(path, text)` of `files` into a fresh
/// directory, and returns the directory.
fn input_scratch(app: &str, files: &[(&str, &str)]) -> std::path::PathBuf {
    let n = SCRATCH_COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("vyrn_lsp_origin_{}_{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for (path, text) in files {
        let p = dir.join(path);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }
    std::fs::write(dir.join("app.vyrn"), app).unwrap();
    dir
}

/// Opens the [`input_scratch`] app and returns the first diagnostic published
/// into the file named `needle` as `(line, character, message)`, 0-based.
fn first_input_diag(app: &str, files: &[(&str, &str)], needle: &str) -> (i64, i64, String) {
    let dir = input_scratch(app, files);
    let mut client = spawn_client();
    did_open(&mut client, &file_uri(&dir.join("app.vyrn")), "vyrn", app);
    let note = read_nonempty_diags_for(&mut client, needle);
    let d0 = &note["params"]["diagnostics"][0];
    let start = &d0["range"]["start"];
    let msg = d0["message"].as_str().unwrap_or("").to_string();
    let _ = client.child.kill();
    let _ = std::fs::remove_dir_all(&dir);
    (
        start["line"].as_i64().unwrap(),
        start["character"].as_i64().unwrap(),
        msg,
    )
}

/// The `head` accessor compiles under a private name, and its declaration
/// still maps to its own line.
#[test]
fn page_head_declaration_error_maps_to_its_line() {
    let page = "<script>\nimport { Head, Query, noHead, query } from \"std/web/pages\"\n\
        type Row = { title: String }\n\
        export fn head(d: Rowe) -> Head {\n    return noHead()\n}\n\
        export fn data() -> Query<Row> {\n    return query(() -> Row { title: \"x\" })\n}\n\
        </script>\n<template>\n<main>x</main>\n</template>\n";
    let (line, col, msg) = first_input_diag(ROUTES_APP, &[("routes/index.vyx", page)], "index.vyx");
    assert!(msg.contains("Rowe"), "{msg}");
    assert_eq!((line, col), (3, 0), "{msg}");
}

/// Like the `head` accessor, the `data` accessor maps to its own line.
#[test]
fn page_data_declaration_error_maps_to_its_line() {
    let page = "<script>\nimport { Query, query } from \"std/web/pages\"\n\
        export fn data() -> Query<Rowx> {\n    return query(() -> 1)\n}\n</script>\n\
        <template>\n<main>x</main>\n</template>\n";
    let (line, col, msg) = first_input_diag(ROUTES_APP, &[("routes/index.vyx", page)], "index.vyx");
    assert!(msg.contains("Rowx"), "{msg}");
    assert_eq!((line, col), (2, 0), "{msg}");
}

const CARD_APP: &str = "import { components } from \"std/vyx\"\n\
    import { list } from components(\"./comp\")\n\
    fn main() -> Int64 { return 0 }\n";
const CARD_VYX: &str = "<script>\nprops { title: String, count: Int64 }\n</script>\n\
    <template>\n<li>{{ title }} {{ count }}</li>\n</template>\n";

/// Each argument of a child component call sits on its own line under its
/// attribute's origin. `    <Card :title="` is 18 bytes.
#[test]
fn child_argument_error_maps_to_its_column() {
    let list = "<script>\nprops { rows: Array<String> }\n</script>\n<template>\n<ul>\n\
        \x20   <Card :title=\"rows.nam\" :count=\"1\"/>\n</ul>\n</template>\n";
    let files = [("comp/Card.vyx", CARD_VYX), ("comp/List.vyx", list)];
    let (line, col, msg) = first_input_diag(CARD_APP, &files, "List.vyx");
    assert!(msg.contains("nam"), "{msg}");
    assert_eq!((line, col), (5, 18), "{msg}");
}

/// A name inside a child component's argument resolves to its declaration.
#[test]
fn child_argument_definition_reaches_the_declaration() {
    let list = "<script>\nimport { format, fromMillis } from \"std/time\"\n</script>\n\
        <template>\n<ul>\n\x20   <Card :title=\"format(fromMillis(0))\" :count=\"1\"/>\n</ul>\n</template>\n";
    let dir = input_scratch(
        CARD_APP,
        &[("comp/Card.vyx", CARD_VYX), ("comp/List.vyx", list)],
    );
    let mut client = spawn_client();
    did_open(
        &mut client,
        &file_uri(&dir.join("app.vyrn")),
        "vyrn",
        CARD_APP,
    );
    let _ = read_diags_for(&mut client, "List.vyx");
    let uri = file_uri(&dir.join("comp/List.vyx"));
    did_open(&mut client, &uri, "vyx", list);
    let (l, c) = pos_after(list, ":title=\"for");
    let target = definition_target(&mut client, &uri, l, c).expect("definition in an argument");
    assert!(target.ends_with("time.vyrn"), "{target}");
    let _ = std::fs::remove_dir_all(&dir);
}

const SHOP_APP: &str = "import { components } from \"std/vyx\"\n\
    import { listing } from components(\"./comp\")\n\
    fn main() -> Int64 { return 0 }\n";
const SHOP_MODELS: &str =
    "/// One line of the order.\nexport type Item = { id: Int64, name: String, qty: Int64 }\n";
/// Imports `Item` as `SHOP_LISTING` does, so the generated module keeps
/// `SHOP_LISTING`'s import line and drops this one.
const SHOP_ROW: &str = "<script>\nimport { Item } from \"./models\"\nprops { item: Item }\n\
    </script>\n<template>\n<li>{{ item.name }}</li>\n</template>\n";
const SHOP_LISTING: &str = "<script>\nimport { Item } from \"./models\"\n\
    props { items: Array<Item> }\n</script>\n<template>\n<ul>\n\
    <Row v-for=\"it in items\" :key=\"it.id\" :item=\"it\"/>\n</ul>\n</template>\n";

/// Opens the shop app, which records the components' owner, then the
/// component `name` of the shop with the text `text`, and returns the client
/// and the component's URI. Each component imports its record type from a file
/// beside it, which resolves only beside the `.vyx`.
fn open_shop(name: &str, text: &str) -> (LspClient, String) {
    let files = [
        ("comp/models.vyrn", SHOP_MODELS),
        ("comp/Row.vyx", SHOP_ROW),
        ("comp/Listing.vyx", SHOP_LISTING),
    ]
    .map(|(path, t)| (path, if path.ends_with(name) { text } else { t }));
    let dir = input_scratch(SHOP_APP, &files);
    let mut client = spawn_client();
    did_open(
        &mut client,
        &file_uri(&dir.join("app.vyrn")),
        "vyrn",
        SHOP_APP,
    );
    let _ = read_diags_for(&mut client, name);
    let uri = file_uri(&dir.join("comp").join(name));
    did_open(&mut client, &uri, "vyx", text);
    (client, uri)
}

#[test]
fn vyx_hover_on_a_prop_type_shows_the_imported_type() {
    let (mut client, uri) = open_shop("Row.vyx", SHOP_ROW);
    let (l, c) = pos_after(SHOP_ROW, "props { item: It");
    let hover = hover_value(&mut client, &uri, l, c).unwrap_or_default();
    assert!(
        hover.contains("type Item = {") && hover.contains("One line of the order."),
        "{hover}"
    );
}

#[test]
fn vyx_hover_on_a_field_shows_its_type() {
    let (mut client, uri) = open_shop("Row.vyx", SHOP_ROW);
    let (l, c) = pos_after(SHOP_ROW, "item.na");
    let hover = hover_value(&mut client, &uri, l, c).unwrap_or_default();
    assert!(hover.contains("name: String"), "{hover}");
}

#[test]
fn vyx_member_completion_offers_the_imported_fields() {
    let (mut client, uri) = open_shop("Row.vyx", SHOP_ROW);
    let (l, c) = pos_after(SHOP_ROW, "item.");
    let labels = completion_labels(&mut client, &uri, l, c);
    for field in ["id", "name", "qty"] {
        assert!(labels.iter().any(|x| x == field), "{field}: {labels:?}");
    }
}

/// The generated module drops `SHOP_ROW`'s import line as a repeat of
/// `SHOP_LISTING`'s.
#[test]
fn vyx_hover_on_a_repeated_import_shows_the_type() {
    let (mut client, uri) = open_shop("Row.vyx", SHOP_ROW);
    let (l, c) = pos_after(SHOP_ROW, "import { It");
    let hover = hover_value(&mut client, &uri, l, c).unwrap_or_default();
    assert!(hover.contains("type Item = {"), "{hover}");
}

#[test]
fn vyx_hover_on_a_for_name_shows_its_type() {
    let (mut client, uri) = open_shop("Listing.vyx", SHOP_LISTING);
    let (l, c) = pos_after(SHOP_LISTING, "v-for=\"i");
    let hover = hover_value(&mut client, &uri, l, c).unwrap_or_default();
    assert!(hover.contains("it: Item"), "{hover}");
}

#[test]
fn vyx_hover_on_a_component_tag_shows_its_props() {
    let (mut client, uri) = open_shop("Listing.vyx", SHOP_LISTING);
    let (l, c) = pos_after(SHOP_LISTING, "<Ro");
    let hover = hover_value(&mut client, &uri, l, c).unwrap_or_default();
    assert!(hover.contains("fn row(item: Item) -> Html"), "{hover}");
}

/// A region holds a position only up to its end: on `{{ x }} <Row/>` the tag
/// does not map through `x`'s region.
#[test]
fn vyx_hover_on_a_tag_after_an_interpolation_shows_its_props() {
    let listing = SHOP_LISTING.replace("<ul>\n", "<ul>\n{{ items.length }} ");
    let (mut client, uri) = open_shop("Listing.vyx", &listing);
    let (l, c) = pos_after(&listing, "}} <Ro");
    let hover = hover_value(&mut client, &uri, l, c).unwrap_or_default();
    assert!(hover.contains("fn row(item: Item) -> Html"), "{hover}");
}

/// The `v-for` key's splice line sits under the key's origin.
/// `    <li v-for="r in rows" :key="` is 32 bytes.
#[test]
fn v_for_key_error_maps_to_its_column() {
    let widget = "<script>\ntype Row = { name: String }\nprops { rows: Array<Row> }\n</script>\n\
        <template>\n<ul>\n\x20   <li v-for=\"r in rows\" :key=\"r.nam\">x</li>\n</ul>\n</template>\n";
    let (line, col, msg) = first_input_diag(VYX_APP, &[("comp/Widget.vyx", widget)], "Widget.vyx");
    assert!(msg.contains("nam"), "{msg}");
    assert_eq!((line, col), (6, 32), "{msg}");
}

/// Like a page's, a layout's `head` accessor maps to its own line.
#[test]
fn layout_head_error_maps_to_its_line() {
    let layout = "<script>\nimport { Head, stylesheet } from \"std/web/pages\"\nexport fn head() -> Head {\n    return Head { title: None, root: [], nodes: [stylesheet(42)] }\n}\n</script>\n\
        <template>\n<div><slot/></div>\n</template>\n";
    let page = "<template>\n<main>x</main>\n</template>\n";
    let files = [("routes/index.vyx", page), ("routes/layout.vyx", layout)];
    let (line, col, msg) = first_input_diag(ROUTES_APP, &files, "layout.vyx");
    assert!(msg.contains("String"), "{msg}");
    assert_eq!((line, col), (3, 0), "{msg}");
}

/// The break exists only in a `didChange` overlay, so the generator cache must
/// re-verify its inputs through the overlay-aware resolver.
#[test]
fn unsaved_vyx_edit_regenerates_and_squiggles() {
    let dir = vyx_scratch("overlay", VYX_OK);
    let vyx_path = dir.join("comp/Widget.vyx");
    let vyx_uri = file_uri(&vyx_path);
    let mut client = spawn_client();
    did_open(
        &mut client,
        &file_uri(&dir.join("app.vyrn")),
        "vyrn",
        VYX_APP,
    );
    // The first analysis records which root owns the `.vyx`.
    let _ = read_diags_for(&mut client, "Widget.vyx");
    did_open(&mut client, &vyx_uri, "vyx", VYX_OK);

    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "method": "textDocument/didChange",
        "params": {
            "textDocument": { "uri": vyx_uri, "version": 2 },
            "contentChanges": [{ "text": VYX_LEX_ERROR }]
        }
    }));

    let note = read_nonempty_diags_for(&mut client, "Widget.vyx");
    let diags = note
        .pointer("/params/diagnostics")
        .and_then(|d| d.as_array())
        .expect("diags array");
    let msg = diags[0]
        .get("message")
        .and_then(|m| m.as_str())
        .unwrap_or("");
    assert!(
        msg.contains("unexpected character"),
        "the unsaved edit re-generated: {msg}"
    );
    let on_disk = std::fs::read_to_string(&vyx_path).unwrap();
    assert_eq!(on_disk, VYX_OK, "the test must never touch disk");
}

#[test]
fn completion_in_vyx_template_offers_record_fields() {
    let dir = vyx_scratch("comp", VYX_OK);
    let mut client = spawn_client();
    let app_uri = file_uri(&dir.join("app.vyrn"));
    let vyx_uri = file_uri(&dir.join("comp/Widget.vyx"));
    did_open(&mut client, &app_uri, "vyrn", VYX_APP);
    let _ = read_diags_for(&mut client, "Widget.vyx");
    did_open(&mut client, &vyx_uri, "vyx", VYX_OK);

    // Just past `item.` on line 6: `<li>{{ ` is 7 chars.
    let comp_id = serde_json::json!(101);
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "id": comp_id, "method": "textDocument/completion",
        "params": { "textDocument": { "uri": vyx_uri }, "position": { "line": 5, "character": 12 } }
    }));
    let resp = client.read_response(&comp_id);
    let items = resp
        .get("result")
        .and_then(|r| r.as_array())
        .expect("completion list");
    let labels: Vec<&str> = items
        .iter()
        .filter_map(|i| i.get("label").and_then(|l| l.as_str()))
        .collect();
    assert!(
        labels.contains(&"title"),
        "offers the record field `title`: {labels:?}"
    );
}

/// 0-based (line, char) just past the first occurrence of `needle` in `text`.
fn pos_after(text: &str, needle: &str) -> (u32, u32) {
    let idx = text
        .find(needle)
        .unwrap_or_else(|| panic!("needle {needle:?} not found"))
        + needle.len();
    let pre = &text[..idx];
    let line = pre.matches('\n').count() as u32;
    let col = (pre.len() - pre.rfind('\n').map(|i| i + 1).unwrap_or(0)) as u32;
    (line, col)
}

/// The `md` breakpoint makes `md:` variants exist.
const THEMED_THEME: &str =
    "{ \"colors\": { \"brand\": { \"500\": \"#4f46e5\", \"600\": \"#4338ca\" } },\n\
  \"spacing\": { \"2\": \"0.5rem\", \"4\": \"1rem\" },\n\
  \"breakpoints\": { \"md\": \"768px\" },\n\
  \"safelist\": [\"book-card\"] }";

const THEMED_APP: &str = "import { components } from \"std/vyx\"\n\
    import { widget } from components(\"./comp\", \"\", \"./theme.json\")\n\
    fn main() -> Int64 { return 0 }\n";

const THEMED_VYX: &str = "<script>\n\
    type TransKey = String where value =~ \"(home|about)\"\n\
    fn t(k: TransKey) -> String { return k }\n\
    fn pick(c: String) -> String { return c.copy() }\n\
    props { x: String }\n\
    </script>\n\
    <template>\n\
    <div class=\"flex p-4\"><span class=\"book-card\">{{ x }}</span><p class=\"bg-brand-500 md:hover:bg-brand-600\">{{ t(\"home\") }}</p><b :class='pick(\"px-2\")'>{{ x }}</b></div>\n\
    </template>\n";

fn themed_scratch() -> std::path::PathBuf {
    let n = SCRATCH_COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("vyrn_lsp_themed_{}_{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("comp")).unwrap();
    std::fs::write(dir.join("comp/Widget.vyx"), THEMED_VYX).unwrap();
    std::fs::write(dir.join("app.vyrn"), THEMED_APP).unwrap();
    std::fs::write(dir.join("theme.json"), THEMED_THEME).unwrap();
    dir
}

/// Opens the themed app, which records the widget's owner, then the widget.
/// Returns the client and the widget's URI.
fn open_themed() -> (LspClient, String) {
    let dir = themed_scratch();
    let mut client = spawn_client();
    let app_uri = file_uri(&dir.join("app.vyrn"));
    did_open(&mut client, &app_uri, "vyrn", THEMED_APP);
    let _ = read_diags_for(&mut client, "Widget.vyx");
    let vyx_uri = file_uri(&dir.join("comp/Widget.vyx"));
    did_open(&mut client, &vyx_uri, "vyx", THEMED_VYX);
    (client, vyx_uri)
}

fn completion_labels(client: &mut LspClient, uri: &str, line: u32, ch: u32) -> Vec<String> {
    let id = serde_json::json!(format!("c{line}_{ch}"));
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "id": id, "method": "textDocument/completion",
        "params": { "textDocument": { "uri": uri }, "position": { "line": line, "character": ch } }
    }));
    let resp = client.read_response(&id);
    let items = resp
        .get("result")
        .and_then(|r| r.as_array())
        .cloned()
        .unwrap_or_default();
    items
        .iter()
        .filter_map(|i| i.get("label").and_then(|l| l.as_str()).map(String::from))
        .collect()
}

fn hover_value(client: &mut LspClient, uri: &str, line: u32, ch: u32) -> Option<String> {
    let id = serde_json::json!(format!("h{line}_{ch}"));
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "id": id, "method": "textDocument/hover",
        "params": { "textDocument": { "uri": uri }, "position": { "line": line, "character": ch } }
    }));
    let resp = client.read_response(&id);
    resp.pointer("/result/contents/value")
        .and_then(|v| v.as_str())
        .map(String::from)
}

/// The target URI of a scalar `Location` definition; `None` for no definition.
fn definition_target(client: &mut LspClient, uri: &str, line: u32, ch: u32) -> Option<String> {
    let id = serde_json::json!(format!("d{line}_{ch}"));
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "id": id, "method": "textDocument/definition",
        "params": { "textDocument": { "uri": uri }, "position": { "line": line, "character": ch } }
    }));
    let resp = client.read_response(&id);
    (resp
        .pointer("/result/uri")
        .or_else(|| resp.pointer("/result/0/targetUri")))
    .and_then(|u| u.as_str())
    .map(String::from)
}

/// Utilities, a safelisted name and variants, filtered by the token under the
/// cursor.
#[test]
fn class_token_completion_offers_tw_alphabet() {
    let (mut client, uri) = open_themed();
    let (l, c) = pos_after(THEMED_VYX, "flex p");
    let labels = completion_labels(&mut client, &uri, l, c);
    assert!(
        labels.contains(&"p-4".to_string()),
        "utility p-4 offered: {labels:?}"
    );
    assert!(
        labels.contains(&"px-2".to_string()),
        "utility px-2 offered: {labels:?}"
    );
    assert!(
        !labels.contains(&"widget".to_string()),
        "no top-level leak: {labels:?}"
    );

    let (l, c) = pos_after(THEMED_VYX, "\"book");
    let labels = completion_labels(&mut client, &uri, l, c);
    assert!(
        labels.contains(&"book-card".to_string()),
        "safelisted offered: {labels:?}"
    );

    let (l, c) = pos_after(THEMED_VYX, "md:h");
    let labels = completion_labels(&mut client, &uri, l, c);
    assert!(
        labels.iter().any(|s| s.starts_with("md:hover:")),
        "md:hover: variants offered: {labels:?}"
    );
}

#[test]
fn hover_on_class_shows_css_or_safelisted() {
    let (mut client, uri) = open_themed();
    let (l, c) = pos_after(THEMED_VYX, "bg-brand-5");
    let v = hover_value(&mut client, &uri, l, c).expect("hover on utility class");
    assert!(
        v.contains("background-color:#4f46e5"),
        "utility CSS rule: {v}"
    );

    let (l, c) = pos_after(THEMED_VYX, "book-car");
    let v = hover_value(&mut client, &uri, l, c).expect("hover on safelisted class");
    assert!(v.contains("safelisted"), "safelisted note: {v}");
}

/// A string literal anywhere in a `:class` expression answers from the theme.
#[test]
fn class_literal_inside_a_class_expression_completes_and_hovers() {
    let (mut client, uri) = open_themed();
    let (l, c) = pos_after(THEMED_VYX, "pick(\"px-");
    let labels = completion_labels(&mut client, &uri, l, c);
    assert!(labels.contains(&"px-2".to_string()), "{labels:?}");
    let v = hover_value(&mut client, &uri, l, c).expect("hover on the nested class");
    assert!(v.contains("padding"), "utility CSS rule: {v}");
}

/// The origin map's forward direction routes string-literal contexts too.
#[test]
fn transkey_completion_inside_mustache() {
    let (mut client, uri) = open_themed();
    let (l, c) = pos_after(THEMED_VYX, "t(\"");
    let labels = completion_labels(&mut client, &uri, l, c);
    assert!(
        labels.contains(&"home".to_string()),
        "TransKey home: {labels:?}"
    );
    assert!(
        labels.contains(&"about".to_string()),
        "TransKey about: {labels:?}"
    );
}

// Structural completion comes from the claiming generator module's
// `vyrnComplete*`, so it needs a root that claims the file, not one whose
// generation succeeds: `<Book>` names no component.
const STRUCT_APP: &str = "import { components } from \"std/vyx\"\n\
    import { panel } from components(\"./widgets\")\n\
    fn main() -> Int64 { return 0 }\n";

const STRUCT_PANEL: &str = "<template>\n\
    <Book></Book>\n\
    <BookCard t></BookCard>\n\
    <a v-i></a>\n\
    <button @cl></button>\n\
    </template>\n";

const STRUCT_CARD: &str = "<script>\nprops { title: String, url: String }\n</script>\n\
    <template>\n<div>{{ title }}</div>\n</template>\n";

fn struct_dir() -> std::path::PathBuf {
    let n = SCRATCH_COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("vyrn_lsp_struct_{}_{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("widgets")).unwrap();
    std::fs::write(
        dir.join("vyrn.von"),
        r#"import type { Project } from "std/project"
Project {}
"#,
    )
    .unwrap();
    std::fs::write(dir.join("app.vyrn"), STRUCT_APP).unwrap();
    std::fs::write(dir.join("widgets/Panel.vyx"), STRUCT_PANEL).unwrap();
    std::fs::write(dir.join("widgets/BookCard.vyx"), STRUCT_CARD).unwrap();
    dir.join("widgets")
}

#[test]
fn component_tag_completion() {
    let dir = struct_dir();
    let mut client = spawn_client();
    let uri = file_uri(&dir.join("Panel.vyx"));
    did_open(&mut client, &uri, "vyx", STRUCT_PANEL);
    let (l, c) = pos_after(STRUCT_PANEL, "<Book");
    let labels = completion_labels(&mut client, &uri, l, c);
    assert!(
        labels.contains(&"BookCard".to_string()),
        "sibling component offered: {labels:?}"
    );
}

/// A component tag is no identifier in the generated module; its definition
/// is the sibling file the editor companion names, from an open or a close tag.
#[test]
fn component_tag_definition_opens_the_sibling() {
    let dir = struct_dir();
    let mut client = spawn_client();
    let uri = file_uri(&dir.join("Panel.vyx"));
    did_open(&mut client, &uri, "vyx", STRUCT_PANEL);
    for typed in ["<BookC", "</BookC"] {
        let (l, c) = pos_after(STRUCT_PANEL, typed);
        let target = definition_target(&mut client, &uri, l, c).expect("definition on a tag");
        assert!(target.ends_with("BookCard.vyx"), "{typed}: {target}");
    }
    let (l, c) = pos_after(STRUCT_PANEL, "<Bo");
    assert_eq!(
        definition_target(&mut client, &uri, l, c),
        None,
        "no Book.vyx"
    );
}

/// The editor reads the manifest's `proved` key as `vyrn check` does: a check
/// a module under its globs keeps is a diagnostic with the reason, and the same
/// body outside them is accepted.
#[test]
fn a_kept_check_in_a_proved_module_is_a_diagnostic() {
    let n = SCRATCH_COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("vyrn_lsp_proved_{}_{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("core")).unwrap();
    std::fs::write(
        dir.join("vyrn.von"),
        r#"import type { Project } from "std/project"
Project { proved: ["core/**"] }
"#,
    )
    .unwrap();
    let src = "export fn get(xs: Array<Int64>, i: Int64) -> Int64 {
    return xs[i]
}
";
    std::fs::write(dir.join("core/get.vyrn"), src).unwrap();
    std::fs::write(dir.join("get.vyrn"), src).unwrap();
    let mut client = spawn_client();
    let messages = |client: &mut LspClient, file: &str| {
        let uri = file_uri(&dir.join(file));
        did_open(client, &uri, "vyrn", src);
        let notif = read_diags_for(client, file);
        let diags = notif
            .pointer("/params/diagnostics")
            .and_then(|d| d.as_array())
            .cloned();
        (diags.unwrap_or_default().iter())
            .filter_map(|d| Some(d.get("message")?.as_str()?.to_string()))
            .collect::<Vec<_>>()
    };
    let proved = messages(&mut client, "core/get.vyrn");
    assert!(
        proved.iter().any(|m| m.starts_with(
            "the index check stays at run time, and this module is in `proved` (vyrn.von)"
        )),
        "{proved:?}"
    );
    assert_eq!(messages(&mut client, "get.vyrn"), Vec::<String>::new());
}

/// The `inputs` globs of a workspace folder's `vyrn.von` reach the client as
/// dynamic registrations, one per method the client can register, each with
/// the globs relative to the manifest's directory.
#[test]
fn the_manifest_inputs_globs_are_registered_with_the_client() {
    let n = SCRATCH_COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("vyrn_lsp_inputs_{}_{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("vyrn.von"),
        r#"import type { Project } from "std/project"
Project { inputs: ["**/*.tbl"] }
"#,
    )
    .unwrap();
    let mut client = LspClient::spawn().expect("spawn vyrn-lsp");
    let caps = serde_json::json!({ "textDocument": {
        "synchronization": { "dynamicRegistration": true },
        "hover": { "dynamicRegistration": true },
        "completion": { "dynamicRegistration": false }
    } });
    let init_id = serde_json::json!(1);
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "id": init_id, "method": "initialize",
        "params": { "capabilities": caps, "processId": null, "workspaceFolders": [
            { "uri": file_uri(&dir), "name": "w" }
        ] }
    }));
    let _ = client.read_response(&init_id);
    client.send(&serde_json::json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }));
    // The languages map's defaults register first, whatever the folder holds.
    let register = loop {
        let r = client.read_notification("client/registerCapability");
        if r["id"] != "vyrn/languages" {
            break r;
        }
    };
    let regs = register["params"]["registrations"].as_array().unwrap();
    let methods: Vec<&str> = regs.iter().filter_map(|r| r["method"].as_str()).collect();
    assert_eq!(
        methods,
        [
            "textDocument/didOpen",
            "textDocument/didChange",
            "textDocument/didClose",
            "textDocument/hover"
        ],
        "{register}"
    );
    let filter = &regs[0]["registerOptions"]["documentSelector"][0]["pattern"];
    assert_eq!(filter["pattern"], "**/*.tbl", "{register}");
    let base = filter["baseUri"].as_str().unwrap();
    let leaf = dir.file_name().unwrap().to_string_lossy().into_owned();
    assert!(base.trim_end_matches('/').ends_with(&leaf), "{base}");
    assert_eq!(regs[1]["registerOptions"]["syncKind"], 1, "{register}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn component_prop_completion() {
    let dir = struct_dir();
    let mut client = spawn_client();
    let uri = file_uri(&dir.join("Panel.vyx"));
    did_open(&mut client, &uri, "vyx", STRUCT_PANEL);
    let (l, c) = pos_after(STRUCT_PANEL, "<BookCard t");
    let labels = completion_labels(&mut client, &uri, l, c);
    assert!(
        labels.contains(&"title".to_string()),
        "prop title offered: {labels:?}"
    );
    assert!(
        labels.contains(&":url".to_string()),
        "dynamic-bound prop offered: {labels:?}"
    );
}

#[test]
fn attribute_and_event_completion() {
    let dir = struct_dir();
    let mut client = spawn_client();
    let uri = file_uri(&dir.join("Panel.vyx"));
    did_open(&mut client, &uri, "vyx", STRUCT_PANEL);

    let (l, c) = pos_after(STRUCT_PANEL, "<a v-i");
    let labels = completion_labels(&mut client, &uri, l, c);
    assert!(
        labels.contains(&"v-if".to_string()),
        "directive v-if: {labels:?}"
    );
    assert!(
        labels.contains(&"href".to_string()),
        "element attr href on <a>: {labels:?}"
    );

    let (l, c) = pos_after(STRUCT_PANEL, "@cl");
    let labels = completion_labels(&mut client, &uri, l, c);
    assert!(
        labels.contains(&"@click".to_string()),
        "event @click: {labels:?}"
    );
}

/// The server's token-type legend, in order; keep equal to
/// `semantic_tokens_legend`.
const SEM_TYPES: &[&str] = &[
    "namespace",
    "type",
    "parameter",
    "variable",
    "property",
    "function",
    "method",
    "macro",
    "keyword",
    "comment",
    "string",
    "number",
    "operator",
    "regexp",
    "decorator",
    "escapeSequence",
    "regexpGroup",
    "regexpQuantifier",
    "regexpAlternation",
    "regexpLookaround",
    "regexpAnchor",
];

/// One decoded semantic token at an absolute 0-based position; `mods` is the
/// modifier bitset.
#[derive(Debug, Clone)]
#[allow(dead_code)] // `len` and `mods` show in failure output only
struct SemTok {
    line: u32,
    ch: u32,
    len: u32,
    ty: String,
    mods: u32,
}

/// Requests `semanticTokens/full` and decodes the delta stream to absolute
/// positions.
fn semantic_tokens_full(client: &mut LspClient, uri: &str) -> Vec<SemTok> {
    let id = serde_json::json!("sem_full");
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "id": id, "method": "textDocument/semanticTokens/full",
        "params": { "textDocument": { "uri": uri } }
    }));
    let resp = client.read_response(&id);
    let raw: Vec<u32> = resp
        .pointer("/result/data")
        .and_then(|d| d.as_array())
        .expect("semanticTokens result.data")
        .iter()
        .map(|v| v.as_u64().unwrap() as u32)
        .collect();
    let mut out = Vec::new();
    let (mut line, mut ch) = (0u32, 0u32);
    for chunk in raw.chunks(5) {
        let (dl, ds) = (chunk[0], chunk[1]);
        if dl == 0 {
            ch += ds;
        } else {
            line += dl;
            ch = ds;
        }
        out.push(SemTok {
            line,
            ch,
            len: chunk[2],
            ty: SEM_TYPES[chunk[3] as usize].to_string(),
            mods: chunk[4],
        });
    }
    out
}

/// The 0-based (line, char) of the first occurrence of `name` on 1-based `line`.
fn at(src: &str, line: usize, name: &str) -> (u32, u32) {
    let text = src
        .lines()
        .nth(line - 1)
        .unwrap_or_else(|| panic!("no line {line}"));
    let col = text
        .find(name)
        .unwrap_or_else(|| panic!("`{name}` not on line {line}: {text:?}"));
    ((line - 1) as u32, col as u32)
}

fn kind_at(toks: &[SemTok], line: u32, ch: u32) -> Option<&str> {
    toks.iter()
        .find(|t| t.line == line && t.ch == ch)
        .map(|t| t.ty.as_str())
}

/// An import specifier gets its real kind, which a TextMate grammar cannot
/// give.
#[test]
fn semantic_tokens_classify_by_kind() {
    let dir = std::env::temp_dir().join(format!("vyrn-lsp-sem-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("lib.vyrn"),
        "export fn greet(name: String) -> String {\n    return name\n}\n\
         export type Red = {} export type Green = {} export type Blue = {} export type Color = Red | Green | Blue\n",
    )
    .unwrap();
    let main_src = "import { greet, Color, Green } from \"./lib\"\n\
\n\
type Point = { x: Int64, y: Int64 }\n\
\n\
fn dist(p: Point) -> Int64 {\n\
    return p.x + p.y\n\
}\n\
\n\
fn pick() -> Color {\n\
    return Green\n\
}\n\
\n\
fn main() -> Int64 {\n\
    let msg = greet(\"hi\")\n\
    return dist(Point { x: 1, y: 2 })\n\
}\n";
    let root_path = dir.join("main.vyrn");
    std::fs::write(&root_path, main_src).unwrap();
    let uri = format!("file:///{}", root_path.to_string_lossy().replace('\\', "/"));

    let mut client = spawn_client();
    did_open(&mut client, &uri, "vyrn", main_src);
    let _ = client.read_notification("textDocument/publishDiagnostics");

    let toks = semantic_tokens_full(&mut client, &uri);
    assert!(!toks.is_empty(), "semantic tokens returned");

    let (l, c) = at(main_src, 1, "greet");
    assert_eq!(
        kind_at(&toks, l, c),
        Some("function"),
        "import specifier `greet` → function"
    );
    let (l, c) = at(main_src, 1, "Color");
    assert_eq!(
        kind_at(&toks, l, c),
        Some("type"),
        "import specifier `Color` → type"
    );

    let (l, c) = at(main_src, 5, "dist");
    assert_eq!(
        kind_at(&toks, l, c),
        Some("function"),
        "`dist` decl → function"
    );
    let (l, c) = at(main_src, 5, "p");
    assert_eq!(
        kind_at(&toks, l, c),
        Some("parameter"),
        "param `p` → parameter"
    );
    let (l, c) = at(main_src, 5, "Point");
    assert_eq!(
        kind_at(&toks, l, c),
        Some("type"),
        "`Point` annotation → type"
    );

    let (l, c) = at(main_src, 6, "p.x");
    assert_eq!(
        kind_at(&toks, l, c + 2),
        Some("property"),
        "`p.x` field → property"
    );

    let (l, c) = at(main_src, 14, "msg");
    assert_eq!(
        kind_at(&toks, l, c),
        Some("variable"),
        "`let msg` → variable"
    );
    let (l, c) = at(main_src, 14, "greet");
    assert_eq!(
        kind_at(&toks, l, c),
        Some("function"),
        "call `greet` → function"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

/// At the import site, not only the use site.
#[test]
fn hover_on_import_specifier_shows_signature() {
    let dir = std::env::temp_dir().join(format!("vyrn-lsp-imphover-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("lib.vyrn"),
        "export fn greet(name: String) -> String {\n    return name\n}\n",
    )
    .unwrap();
    let main_src = "import { greet } from \"./lib\"\n\nfn main() -> Int64 {\n    return 0\n}\n";
    let root_path = dir.join("main.vyrn");
    std::fs::write(&root_path, main_src).unwrap();
    let uri = format!("file:///{}", root_path.to_string_lossy().replace('\\', "/"));

    let mut client = spawn_client();
    did_open(&mut client, &uri, "vyrn", main_src);
    let _ = client.read_notification("textDocument/publishDiagnostics");

    let (l, c) = at(main_src, 1, "greet");
    let v = hover_value(&mut client, &uri, l, c).expect("hover at import specifier");
    assert!(
        v.contains("greet"),
        "import-site hover shows the signature: {v}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

/// A std generator the root only runs is no part of the linked program, and
/// its name still hovers, in the import list and in the annotation.
#[test]
fn hover_on_a_generator_shows_its_signature_in_the_import_and_the_annotation() {
    let dir = std::env::temp_dir().join(format!("vyrn-lsp-genhover-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let main_src = "import { cli } from \"std/cli\"\n\
        \n\
        @cli\n\
        type Opts = { port: Int64 }\n\
        \n\
        fn main() -> Int64 {\n    print(helpOpts())\n    return 0\n}\nimport { print } from \"std/io\"\n";
    let root_path = dir.join("main.vyrn");
    std::fs::write(&root_path, main_src).unwrap();
    let uri = format!("file:///{}", root_path.to_string_lossy().replace('\\', "/"));

    let mut client = spawn_client();
    did_open(&mut client, &uri, "vyrn", main_src);
    let _ = client.read_notification("textDocument/publishDiagnostics");
    for line in [1, 3] {
        let (l, c) = at(main_src, line, "cli");
        let v = hover_value(&mut client, &uri, l, c).expect("hover on `cli`");
        assert!(
            v.contains("fn cli(t: TypeCode, iface: ModuleInterface) -> Code"),
            "line {line}: {v}"
        );
        assert!(v.contains("Writes `parse<Name>`"), "line {line}: {v}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Template tokens classify through the origin map.
#[test]
fn semantic_tokens_in_vyx_template() {
    let dir = vyx_scratch("sem", VYX_OK);
    let mut client = spawn_client();
    let app_uri = file_uri(&dir.join("app.vyrn"));
    let vyx_uri = file_uri(&dir.join("comp/Widget.vyx"));
    did_open(&mut client, &app_uri, "vyrn", VYX_APP);
    let _ = read_diags_for(&mut client, "Widget.vyx");
    did_open(&mut client, &vyx_uri, "vyx", VYX_OK);

    let toks = semantic_tokens_full(&mut client, &vyx_uri);
    // `<li>{{ item.title }}` on line 6: `item` at char 7, `title` at char 12.
    assert_eq!(
        kind_at(&toks, 5, 7),
        Some("parameter"),
        "template `item` (prop) → parameter: {toks:?}"
    );
    assert_eq!(
        kind_at(&toks, 5, 12),
        Some("property"),
        "template `title` field → property: {toks:?}"
    );
}

// The `<script>` section carries origins for its import and helper lines, and
// pages, layouts and errors compile against the real route file.

/// The component's `<script>` imports `std/time` selectively and as a
/// namespace, and declares helper fns.
const PAGES_APP: &str = "import { components } from \"std/vyx\"\n\
    import { widget } from components(\"./comp\")\n\
    fn main() -> Int64 { return 0 }\n";
const PAGES_VYX: &str = "<script>\n\
    import { format, fromMillis } from \"std/time\"\n\
    import * as clk from \"std/time\"\n\
    fn shown() -> String { return format(fromMillis(0)) }\n\
    fn now() -> String { return clk.format(clk.fromMillis(0)) }\n\
    props { x: String }\n\
    </script>\n\
    <template>\n\
    <li>{{ shown() }} {{ x }} {{ now() }}</li>\n\
    </template>\n";

#[test]
fn vyx_script_import_hover_and_classification() {
    let n = SCRATCH_COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("vyrn_lsp_pages_c_{}_{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("comp")).unwrap();
    std::fs::write(dir.join("comp/Widget.vyx"), PAGES_VYX).unwrap();
    std::fs::write(dir.join("app.vyrn"), PAGES_APP).unwrap();
    let mut client = spawn_client();
    let app_uri = file_uri(&dir.join("app.vyrn"));
    let vyx_uri = file_uri(&dir.join("comp/Widget.vyx"));
    did_open(&mut client, &app_uri, "vyrn", PAGES_APP);
    let _ = read_diags_for(&mut client, "Widget.vyx");
    did_open(&mut client, &vyx_uri, "vyx", PAGES_VYX);

    let (hl, hc) = at(PAGES_VYX, 2, "format");
    let v = hover_value(&mut client, &vyx_uri, hl, hc)
        .expect("hover on `.vyx` script import specifier `format`");
    assert!(
        v.contains("format"),
        "import-specifier hover shows the signature: {v}"
    );

    let toks = semantic_tokens_full(&mut client, &vyx_uri);
    let (fl, fc) = at(PAGES_VYX, 2, "format");
    assert_eq!(
        kind_at(&toks, fl, fc),
        Some("function"),
        "import `format` → function: {toks:?}"
    );
    let (ml, mc) = at(PAGES_VYX, 2, "fromMillis");
    assert_eq!(
        kind_at(&toks, ml, mc),
        Some("function"),
        "import `fromMillis` → function: {toks:?}"
    );
    let (cl, cc) = at(PAGES_VYX, 3, "clk");
    assert_eq!(
        kind_at(&toks, cl, cc),
        Some("namespace"),
        "`import * as clk` → namespace: {toks:?}"
    );
    let (sl, sc) = at(PAGES_VYX, 4, "shown");
    assert_eq!(
        kind_at(&toks, sl, sc),
        Some("function"),
        "helper `shown` def → function: {toks:?}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

/// A case is a declared type, the program's own and an ambient one alike, in
/// every position: call, pattern, bare and nested.
#[test]
fn semantic_tokens_classify_cases_as_types() {
    let dir = std::env::temp_dir().join(format!("vyrn-lsp-ctor-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let main_src = "type Circle = { value: Int64 } type Dot = {} type Shape = Circle | Dot\n\
fn make(n: Int64) -> Shape {\n\
    return Circle(n)\n\
}\n\
fn find(x: Int64) -> Result<Int64, String> {\n\
    if x > 0 {\n\
        return Ok(x)\n\
    }\n\
    return Err(\"neg\")\n\
}\n\
fn opt(x: Bool) -> Option<Result<Int64, String>> {\n\
    if x {\n\
        return Some(Ok(1))\n\
    }\n\
    return None\n\
}\n\
fn classify(s: Shape) -> Int64 {\n\
    return match s {\n\
        Circle(r) => r,\n\
        Dot => 0,\n\
    }\n\
}\n\
fn main() -> Int64 { return 0 }\n";
    let root_path = dir.join("main.vyrn");
    std::fs::write(&root_path, main_src).unwrap();
    let uri = file_uri(&root_path);

    let mut client = spawn_client();
    did_open(&mut client, &uri, "vyrn", main_src);
    let _ = client.read_notification("textDocument/publishDiagnostics");

    let toks = semantic_tokens_full(&mut client, &uri);
    let expect = |name: &str, line: usize| {
        let (l, c) = at(main_src, line, name);
        assert_eq!(
            kind_at(&toks, l, c),
            Some("type"),
            "`{name}` on line {line} → type: {toks:?}"
        );
    };
    expect("Circle", 3);
    expect("Ok", 7);
    expect("Err", 9);
    expect("Some", 13);
    expect("Ok", 13);
    expect("None", 15);
    expect("Circle", 19);
    expect("Dot", 20);

    let _ = std::fs::remove_dir_all(&dir);
}

/// A `<script>` helper builds a `Result` with `Ok`, which classifies through the
/// origin map's forward direction as in a plain `.vyrn`.
const CTOR_APP: &str = "import { components } from \"std/vyx\"\n\
    import { widget } from components(\"./comp\")\n\
    fn main() -> Int64 { return 0 }\n";
const CTOR_VYX: &str = "<script>\n\
    fn wrap(n: Int64) -> Result<Int64, String> { return Ok(n) }\n\
    props { x: String }\n\
    </script>\n\
    <template>\n\
    <li>{{ x }}</li>\n\
    </template>\n";

#[test]
fn semantic_tokens_classify_constructor_in_vyx_script() {
    let n = SCRATCH_COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("vyrn_lsp_ctor_{}_{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("comp")).unwrap();
    std::fs::write(dir.join("comp/Widget.vyx"), CTOR_VYX).unwrap();
    std::fs::write(dir.join("app.vyrn"), CTOR_APP).unwrap();
    let mut client = spawn_client();
    let app_uri = file_uri(&dir.join("app.vyrn"));
    let vyx_uri = file_uri(&dir.join("comp/Widget.vyx"));
    did_open(&mut client, &app_uri, "vyrn", CTOR_APP);
    let _ = read_diags_for(&mut client, "Widget.vyx");
    did_open(&mut client, &vyx_uri, "vyx", CTOR_VYX);

    let toks = semantic_tokens_full(&mut client, &vyx_uri);
    let (l, c) = at(CTOR_VYX, 2, "Ok(n)");
    assert_eq!(
        kind_at(&toks, l, c),
        Some("type"),
        "`.vyx` script `Ok` → type: {toks:?}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

/// A `pages` app with one themed route, `routes/index.vyx`.
const PAGES_PAGE_APP: &str = "import { pages } from \"std/web/pages\"\n\
    import { route } from pages(\"./routes\", \"\", \".\")\n\
    fn handle(req: Request) -> Response { return route(req) }\n\
        import { Request, Response } from \"std/http\"\n";
const PAGES_INDEX: &str = "<script>\n\
    import { format, fromMillis } from \"std/time\"\n\
    import * as clk from \"std/time\"\n\
    fn shown() -> String { return format(fromMillis(0)) }\n\
    fn now() -> String { return clk.format(clk.fromMillis(0)) }\n\
    </script>\n\
    <template>\n\
    <main class=\"flex p-4\"><a class=\"mr-2 hover:bg-brand-600\">{{ shown() }}{{ now() }}</a></main>\n\
    </template>\n";

/// A page's origins point at the real route file, not a synthetic one.
#[test]
fn page_semantic_tokens_and_class_completion() {
    let n = SCRATCH_COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("vyrn_lsp_pages_p_{}_{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("routes")).unwrap();
    std::fs::write(dir.join("routes/index.vyx"), PAGES_INDEX).unwrap();
    std::fs::write(dir.join("app.vyrn"), PAGES_PAGE_APP).unwrap();
    std::fs::write(dir.join("theme.json"), THEMED_THEME).unwrap();
    let mut client = spawn_client();
    let app_uri = file_uri(&dir.join("app.vyrn"));
    let index_uri = file_uri(&dir.join("routes/index.vyx"));
    did_open(&mut client, &app_uri, "vyrn", PAGES_PAGE_APP);
    let _ = read_diags_for(&mut client, "index.vyx");
    did_open(&mut client, &index_uri, "vyx", PAGES_INDEX);

    let toks = semantic_tokens_full(&mut client, &index_uri);
    assert!(
        !toks.is_empty(),
        "the page route file now has semantic tokens (was 0)"
    );
    let (fl, fc) = at(PAGES_INDEX, 2, "format");
    assert_eq!(
        kind_at(&toks, fl, fc),
        Some("function"),
        "page import `format` → function: {toks:?}"
    );

    let (l, c) = pos_after(PAGES_INDEX, "flex p");
    let labels = completion_labels(&mut client, &index_uri, l, c);
    assert!(
        labels.contains(&"p-4".to_string()),
        "UtilityClasses class completion on the page: {labels:?}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

/// Prints a hover, semantic-token and completion session on a route page; read
/// it with `--nocapture`. A lean scratch app, not `examples/bin`, because every
/// forward-map request re-runs the owner's generators.
#[test]
fn live_transcript_pagesthemed() {
    let n = SCRATCH_COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("vyrn_lsp_pages_t_{}_{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("routes")).unwrap();
    std::fs::write(dir.join("routes/index.vyx"), PAGES_INDEX).unwrap();
    std::fs::write(dir.join("app.vyrn"), PAGES_PAGE_APP).unwrap();
    std::fs::write(dir.join("theme.json"), THEMED_THEME).unwrap();
    let mut client = spawn_client();
    let app_uri = file_uri(&dir.join("app.vyrn"));
    let index_uri = file_uri(&dir.join("routes/index.vyx"));
    did_open(&mut client, &app_uri, "vyrn", PAGES_PAGE_APP);
    let _ = read_diags_for(&mut client, "index.vyx");
    did_open(&mut client, &index_uri, "vyx", PAGES_INDEX);

    println!("\n===== LIVE TRANSCRIPT (pages route: routes/index.vyx) =====");

    for (label, line, name) in [
        ("format", 2u32, "format"),
        ("fromMillis", 2, "fromMillis"),
        ("clk (ns)", 3, "clk"),
    ] {
        let (l, c) = at(PAGES_INDEX, line as usize, name);
        let h = hover_value(&mut client, &index_uri, l, c).unwrap_or("<none>".into());
        println!(
            "  hover {label:>11} @{}:{} -> {}",
            l + 1,
            c + 1,
            h.replace('\n', " ⏎ ")
        );
    }

    let toks = semantic_tokens_full(&mut client, &index_uri);
    println!("  semanticTokens/full: {} tokens", toks.len());
    for (label, line, name) in [
        ("format", 2u32, "format"),
        ("fromMillis", 2, "fromMillis"),
        ("clk", 3, "clk"),
        ("shown(def)", 4, "shown"),
    ] {
        let (l, c) = at(PAGES_INDEX, line as usize, name);
        println!(
            "  token {label:>11} @{}:{} -> {:?}",
            l + 1,
            c + 1,
            kind_at(&toks, l, c)
        );
    }

    let (cl, cc) = pos_after(PAGES_INDEX, "mr-");
    let labels = completion_labels(&mut client, &index_uri, cl, cc);
    let mr: Vec<&String> = labels
        .iter()
        .filter(|s| s.starts_with("mr-"))
        .take(4)
        .collect();
    println!(
        "  class-completion @{}:{} (in \"mr-2 hover:bg-brand-600\") -> {:?}",
        cl + 1,
        cc + 1,
        mr
    );
    let (hl, hc) = pos_after(PAGES_INDEX, "hover:bg-brand-6");
    let css = hover_value(&mut client, &index_uri, hl, hc).unwrap_or("<none>".into());
    println!(
        "  class-hover @{}:{} (hover:bg-brand-600) -> {}",
        hl + 1,
        hc + 1,
        css.replace('\n', " ⏎ ")
    );
    println!("=========================================================================\n");

    assert!(!toks.is_empty(), "page semantic tokens non-empty");
    let (l, c) = at(PAGES_INDEX, 2, "format");
    assert_eq!(kind_at(&toks, l, c), Some("function"), "format -> function");
    let (l, c) = at(PAGES_INDEX, 3, "clk");
    assert_eq!(kind_at(&toks, l, c), Some("namespace"), "clk -> namespace");
    assert!(
        mr.iter().any(|s| *s == "mr-2"),
        "mr-2 offered in page class completion"
    );
    assert!(
        css.contains("margin") || css.contains("brand") || css.contains("#43"),
        "CSS hover on variant class: {css}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

// The owner-discovery tests open only the `.vyx`, never its owning
// `.vyrn`, as a user does; the server discovers the owner on didOpen.

/// The app root is found through `vyrn.von`.
#[test]
fn open_only_page_vyx_is_fully_analyzed() {
    let n = SCRATCH_COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir =
        std::env::temp_dir().join(format!("vyrn_lsp_openonly_page_{}_{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("routes")).unwrap();
    std::fs::write(dir.join("routes/index.vyx"), PAGES_INDEX).unwrap();
    std::fs::write(dir.join("app.vyrn"), PAGES_PAGE_APP).unwrap();
    std::fs::write(dir.join("theme.json"), THEMED_THEME).unwrap();
    std::fs::write(
        dir.join("vyrn.von"),
        r#"import type { Project } from "std/project"
Project {}
"#,
    )
    .unwrap();

    let mut client = spawn_client();
    let index_uri = file_uri(&dir.join("routes/index.vyx"));
    did_open(&mut client, &index_uri, "vyx", PAGES_INDEX);

    let (hl, hc) = at(PAGES_INDEX, 2, "format");
    let v = hover_value(&mut client, &index_uri, hl, hc)
        .expect("hover works on a standalone-opened page .vyx (owner discovered)");
    assert!(
        v.contains("format"),
        "hover shows the imported signature: {v}"
    );

    let toks = semantic_tokens_full(&mut client, &index_uri);
    assert!(
        !toks.is_empty(),
        "standalone page .vyx has semantic tokens (was 0)"
    );
    let (fl, fc) = at(PAGES_INDEX, 2, "format");
    assert_eq!(
        kind_at(&toks, fl, fc),
        Some("function"),
        "`format` → function: {toks:?}"
    );
    let (ml, mc) = at(PAGES_INDEX, 2, "fromMillis");
    assert_eq!(
        kind_at(&toks, ml, mc),
        Some("function"),
        "`fromMillis` → function: {toks:?}"
    );

    let (dl, dc) = at(PAGES_INDEX, 4, "format");
    let target = definition_target(&mut client, &index_uri, dl, dc)
        .expect("definition jumps from a standalone page .vyx");
    assert!(
        target.contains("time"),
        "definition lands in std/time: {target}"
    );

    let (cl, cc) = pos_after(PAGES_INDEX, "flex p");
    let labels = completion_labels(&mut client, &index_uri, cl, cc);
    assert!(
        labels.contains(&"p-4".to_string()),
        "class completion on a standalone page: {labels:?}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

const OPEN_ONLY_COMP_APP: &str = "import { components } from \"std/vyx\"\n\
    import { widget } from components(\"./widgets\", \"\", \"./theme.json\")\n\
    fn main() -> Int64 { return 0 }\n";
const OPEN_ONLY_WIDGET: &str = "<script>\n\
    import { format, fromMillis } from \"std/time\"\n\
    props { label: String }\n\
    fn shown() -> String { return format(fromMillis(0)) }\n\
    </script>\n\
    <template>\n\
    <section class=\"flex p-4\">{{ shown() }} {{ label }}</section>\n\
    </template>\n";

#[test]
fn open_only_component_vyx_is_fully_analyzed() {
    let n = SCRATCH_COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir =
        std::env::temp_dir().join(format!("vyrn_lsp_openonly_comp_{}_{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("widgets")).unwrap();
    std::fs::write(dir.join("widgets/Widget.vyx"), OPEN_ONLY_WIDGET).unwrap();
    std::fs::write(dir.join("app.vyrn"), OPEN_ONLY_COMP_APP).unwrap();
    std::fs::write(dir.join("theme.json"), THEMED_THEME).unwrap();
    std::fs::write(
        dir.join("vyrn.von"),
        r#"import type { Project } from "std/project"
Project {}
"#,
    )
    .unwrap();

    let mut client = spawn_client();
    let widget_uri = file_uri(&dir.join("widgets/Widget.vyx"));
    did_open(&mut client, &widget_uri, "vyx", OPEN_ONLY_WIDGET);

    let (hl, hc) = at(OPEN_ONLY_WIDGET, 2, "format");
    let v = hover_value(&mut client, &widget_uri, hl, hc)
        .expect("hover works on a standalone-opened component .vyx (owner discovered)");
    assert!(
        v.contains("format"),
        "hover shows the imported signature: {v}"
    );

    let toks = semantic_tokens_full(&mut client, &widget_uri);
    assert!(
        !toks.is_empty(),
        "standalone component .vyx has semantic tokens (was 0)"
    );
    let (fl, fc) = at(OPEN_ONLY_WIDGET, 2, "format");
    assert_eq!(
        kind_at(&toks, fl, fc),
        Some("function"),
        "`format` → function: {toks:?}"
    );
    let (sl, sc) = at(OPEN_ONLY_WIDGET, 4, "shown");
    assert_eq!(
        kind_at(&toks, sl, sc),
        Some("function"),
        "helper `shown` def → function: {toks:?}"
    );

    let (dl, dc) = at(OPEN_ONLY_WIDGET, 4, "format");
    let target = definition_target(&mut client, &widget_uri, dl, dc)
        .expect("definition jumps from a standalone component .vyx");
    assert!(
        target.contains("time"),
        "definition lands in std/time: {target}"
    );

    let (cl, cc) = pos_after(OPEN_ONLY_WIDGET, "flex p");
    let labels = completion_labels(&mut client, &widget_uri, cl, cc);
    assert!(
        labels.contains(&"p-4".to_string()),
        "class completion on a standalone component: {labels:?}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

const FAR_ROOT_APP: &str = "import { pages } from \"std/web/pages\"\n\
    import { route } from pages(\"./app/routes\")\n\
    fn handle(req: Request) -> Response { return route(req) }\n\
        import { Request, Response } from \"std/http\"\n";
const FAR_ROOT_PAGE: &str = "<script>\n\
    import { format, fromMillis } from \"std/time\"\n\
    fn shown() -> String {\n\
    let s = format(fromMillis(0))\n\
    return s\n\
    }\n\
    </script>\n\
    <template>\n\
    <main>{{ shown() }}</main>\n\
    </template>\n";

/// The site's layout: the manifest sits at the repository root, a sibling tree
/// holds more `.vyrn` files than discovery analyzes, and the generating root is
/// two levels above the page.
#[test]
fn page_vyx_finds_a_root_far_below_the_manifest() {
    let n = SCRATCH_COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("vyrn_lsp_far_{}_{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("aaa")).unwrap();
    std::fs::create_dir_all(dir.join("site/app/routes")).unwrap();
    std::fs::write(
        dir.join("vyrn.von"),
        r#"import type { Project } from "std/project"
Project {}
"#,
    )
    .unwrap();
    for i in 0..60 {
        let src = format!("fn f{i}() -> Int64 {{ return {i} }}\n");
        std::fs::write(dir.join(format!("aaa/f{i:02}.vyrn")), src).unwrap();
    }
    std::fs::write(dir.join("site/export.vyrn"), FAR_ROOT_APP).unwrap();
    std::fs::write(dir.join("site/app/routes/index.vyx"), FAR_ROOT_PAGE).unwrap();

    let mut client = spawn_client();
    let uri = file_uri(&dir.join("site/app/routes/index.vyx"));
    did_open(&mut client, &uri, "vyx", FAR_ROOT_PAGE);

    let (hl, hc) = at(FAR_ROOT_PAGE, 2, "format");
    let v = hover_value(&mut client, &uri, hl, hc).expect("hover on the page");
    assert!(v.contains("format"), "hover shows the import: {v}");

    let hints = type_hints(&mut client, &uri);
    assert_eq!(
        hints,
        vec![(3, 5, ": String".to_string())],
        "the hint on `s`"
    );

    let (dl, dc) = at(FAR_ROOT_PAGE, 4, "format");
    let target = definition_target(&mut client, &uri, dl, dc).expect("definition");
    assert!(
        target.contains("time"),
        "definition lands in std/time: {target}"
    );

    let bad = FAR_ROOT_PAGE.replace("{{ shown() }}", "{{ missing() }}");
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "method": "textDocument/didChange",
        "params": {
            "textDocument": { "uri": uri, "version": 2 },
            "contentChanges": [ { "text": bad } ]
        }
    }));
    loop {
        let d = read_diags_for(&mut client, "index.vyx");
        if let Some(first) = d["params"]["diagnostics"]
            .as_array()
            .and_then(|a| a.first())
        {
            assert!(
                first["message"].as_str().unwrap_or("").contains("missing"),
                "the error names the unknown call: {first}"
            );
            break;
        }
    }

    let _ = client.child.kill();
    let _ = std::fs::remove_dir_all(&dir);
}

/// A `.vyx` no root maps gets one warning that names the search, not silence.
#[test]
fn ownerless_vyx_says_what_was_searched() {
    let n = SCRATCH_COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("vyrn_lsp_noowner_{}_{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("routes")).unwrap();
    std::fs::write(
        dir.join("vyrn.von"),
        r#"import type { Project } from "std/project"
Project {}
"#,
    )
    .unwrap();
    std::fs::write(dir.join("routes/index.vyx"), FAR_ROOT_PAGE).unwrap();

    let mut client = spawn_client();
    let uri = file_uri(&dir.join("routes/index.vyx"));
    did_open(&mut client, &uri, "vyx", FAR_ROOT_PAGE);
    let d = read_diags_for(&mut client, "index.vyx");
    let diags = d["params"]["diagnostics"].as_array().unwrap();
    assert_eq!(diags.len(), 1, "one warning: {diags:?}");
    assert_eq!(diags[0]["severity"], 2, "a warning: {diags:?}");
    assert!(
        diags[0]["message"]
            .as_str()
            .unwrap()
            .contains("nearest it under"),
        "names the search: {diags:?}"
    );

    let _ = client.child.kill();
    let _ = std::fs::remove_dir_all(&dir);
}

const TBL_GEN: &str = "export gen fn table(path: String) -> Code {\n\
    let src = match readFile(path) {\n\
    Ok(s) => s,\n\
    Err(e) => \"\",\n\
    }\n\
    return codeAt(path, 1, 1, src)\n\
    }\nimport { readFile } from \"std/files\"\n";
const TBL_APP: &str = "import { table } from \"./gen\"\n\
    import { f } from table(\"./users.tbl\")\n\
    fn main() -> Int64 { return f() }\n";
const TBL_INPUT: &str = "export fn f() -> Int64 { return \"x\" }\n";

/// A generator input of any extension, opened alone, finds the module that
/// claims it and carries its remapped error.
#[test]
fn an_input_of_any_extension_finds_its_claimant() {
    let n = SCRATCH_COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("vyrn_lsp_tbl_{}_{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("vyrn.von"),
        r#"import type { Project } from "std/project"
Project {}
"#,
    )
    .unwrap();
    std::fs::write(dir.join("gen.vyrn"), TBL_GEN).unwrap();
    std::fs::write(dir.join("app.vyrn"), TBL_APP).unwrap();
    std::fs::write(dir.join("users.tbl"), TBL_INPUT).unwrap();

    let mut client = spawn_client();
    let uri = file_uri(&dir.join("users.tbl"));
    did_open(&mut client, &uri, "tbl", TBL_INPUT);
    let d = read_diags_for(&mut client, "users.tbl");
    let diags = d["params"]["diagnostics"].as_array().unwrap();
    assert_eq!(diags.len(), 1, "the remapped type error: {diags:?}");
    assert_eq!(diags[0]["severity"], 1, "an error: {diags:?}");
    assert_eq!(
        diags[0]["range"]["start"]["line"], 0,
        "at its origin: {diags:?}"
    );

    let _ = client.child.kill();
    let _ = std::fs::remove_dir_all(&dir);
}

const SHELL_APP: &str = "import { components } from \"std/vyx\"\n\
    import { shell } from components(\"./widgets\")\n\
    fn main() -> Int64 { return 0 }\n";
const SHELL_VYX: &str = "<script>\n\
    props { label: String }\n\
    </script>\n\
    <template>\n\
    <main><Leaf :text=\"label\"/></main>\n\
    </template>\n";
const LEAF_VYX: &str = "<script>\n\
    props { text: String }\n\
    </script>\n\
    <template>\n\
    <p>{{ text }}</p>\n\
    </template>\n";

/// A component whose template binds only a child's attribute still has an owner.
#[test]
fn vyx_without_interpolation_has_an_owner() {
    let n = SCRATCH_COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("vyrn_lsp_shell_{}_{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("widgets")).unwrap();
    std::fs::write(
        dir.join("vyrn.von"),
        r#"import type { Project } from "std/project"
Project {}
"#,
    )
    .unwrap();
    std::fs::write(dir.join("app.vyrn"), SHELL_APP).unwrap();
    std::fs::write(dir.join("widgets/Shell.vyx"), SHELL_VYX).unwrap();
    std::fs::write(dir.join("widgets/Leaf.vyx"), LEAF_VYX).unwrap();

    let mut client = spawn_client();
    let uri = file_uri(&dir.join("widgets/Shell.vyx"));
    did_open(&mut client, &uri, "vyx", SHELL_VYX);
    let d = read_diags_for(&mut client, "Shell.vyx");
    let diags = d["params"]["diagnostics"].as_array().unwrap();
    assert!(diags.is_empty(), "no ownerless warning: {diags:?}");

    let _ = client.child.kill();
    let _ = std::fs::remove_dir_all(&dir);
}

const OUTLINE_APP: &str = "import { components } from \"std/vyx\"\n\
    import { card } from components(\"./widgets\")\n\
    fn main() -> Int64 { return 0 }\n";
const OUTLINE_VYX: &str = "<script>\n\
    props { label: String }\n\
    type Calm = {} type Loud = {} type Tone = Calm | Loud\n\
    let greeting = \"hi\"\n\
    fn shout(s: String) -> String { return s + greeting }\n\
    </script>\n\
    <template>\n\
    <p>{{ shout(label) }}</p>\n\
    </template>\n";

/// A `.vyx` outline lists its script's declarations at their `.vyx` positions,
/// and not the view function its template becomes.
#[test]
fn vyx_document_symbol_lists_script_declarations() {
    let n = SCRATCH_COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("vyrn_lsp_outline_{}_{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("widgets")).unwrap();
    std::fs::write(
        dir.join("vyrn.von"),
        r#"import type { Project } from "std/project"
Project {}
"#,
    )
    .unwrap();
    std::fs::write(dir.join("app.vyrn"), OUTLINE_APP).unwrap();
    std::fs::write(dir.join("widgets/Card.vyx"), OUTLINE_VYX).unwrap();

    let mut client = spawn_client();
    let uri = file_uri(&dir.join("widgets/Card.vyx"));
    did_open(&mut client, &uri, "vyx", OUTLINE_VYX);
    let id = serde_json::json!("outline");
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "id": id, "method": "textDocument/documentSymbol",
        "params": { "textDocument": { "uri": uri } }
    }));
    let resp = client.read_response(&id);
    let items = resp["result"].as_array().expect("a symbol list");
    let got: Vec<(String, u64, u64, u64)> = items
        .iter()
        .map(|s| {
            (
                s["name"].as_str().unwrap().to_string(),
                s["kind"].as_u64().unwrap(),
                s["range"]["start"]["line"].as_u64().unwrap(),
                s["range"]["start"]["character"].as_u64().unwrap(),
            )
        })
        .collect();
    // LSP SymbolKind: Variable=13, Function=12, Struct=23.
    let want = [
        ("Calm", 23, 2, 5),
        ("Loud", 23, 2, 20),
        ("Tone", 23, 2, 35),
        ("greeting", 13, 3, 4),
        ("shout", 12, 4, 3),
    ];
    let want: Vec<(String, u64, u64, u64)> = want
        .iter()
        .map(|&(n, k, l, c)| (n.to_string(), k, l, c))
        .collect();
    assert_eq!(got, want);

    let _ = client.child.kill();
    let _ = std::fs::remove_dir_all(&dir);
}

/// One `documentHighlight` occurrence: 1-based `line`, 0-based `ch`, and the
/// `DocumentHighlightKind` (2 = Read, 3 = Write). `ch` shows in failure output.
#[derive(Debug)]
struct Highlight {
    line: u32,
    #[allow(dead_code)]
    ch: u32,
    kind: u64,
}

/// Returns the occurrences at 0-based `(line, ch)`; empty when the cursor
/// resolves to no binding, so VS Code does not fall back to word-matching.
///
/// # Panics
///
/// On a null result.
fn document_highlight(client: &mut LspClient, uri: &str, line: u32, ch: u32) -> Vec<Highlight> {
    let id = serde_json::json!(format!("hl{line}_{ch}"));
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "id": id, "method": "textDocument/documentHighlight",
        "params": { "textDocument": { "uri": uri }, "position": { "line": line, "character": ch } }
    }));
    let resp = client.read_response(&id);
    resp.pointer("/result")
        .and_then(|r| r.as_array())
        .expect("documentHighlight must return an array (never null)")
        .iter()
        .map(|h| Highlight {
            line: h
                .pointer("/range/start/line")
                .and_then(|v| v.as_u64())
                .unwrap() as u32
                + 1,
            ch: h
                .pointer("/range/start/character")
                .and_then(|v| v.as_u64())
                .unwrap() as u32,
            kind: h.get("kind").and_then(|k| k.as_u64()).unwrap_or(0),
        })
        .collect()
}

/// `count` is a local in `tally`, a word in a comment, and a binding in `other`.
const HIGHLIGHT_SRC: &str = "\
fn tally() -> Int64 {
    let mut count = 0
    for i in [1, 2, 3] {
        count = count + i
    }
    return count
}

fn other() -> Int64 {
    // this comment mentions count but must never be highlighted
    let count = 99
    return count
}

fn main() -> Int64 { return tally() }
";

/// The declaration is a `Write`, the uses `Read`s; a same-named comment word
/// and an out-of-scope binding are excluded. The provider must be
/// advertised or VS Code word-matches.
#[test]
fn document_highlight_is_scope_aware() {
    let dir = std::env::temp_dir().join(format!("vyrn-lsp-hl-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("hl.vyrn");
    std::fs::write(&path, HIGHLIGHT_SRC).unwrap();
    let uri = file_uri(&path);

    let mut client = LspClient::spawn().expect("spawn vyrn-lsp");
    let init_id = serde_json::json!(1);
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "id": init_id, "method": "initialize",
        "params": { "capabilities": {}, "processId": null }
    }));
    let caps = client.read_response(&init_id);
    assert!(
        caps.pointer("/result/capabilities/documentHighlightProvider")
            .is_some(),
        "documentHighlight capability advertised"
    );
    client.send(&serde_json::json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }));
    did_open(&mut client, &uri, "vyrn", HIGHLIGHT_SRC);

    let (l, c) = at(HIGHLIGHT_SRC, 2, "count");
    let hls = document_highlight(&mut client, &uri, l, c);
    let lines: Vec<u32> = hls.iter().map(|h| h.line).collect();

    assert!(lines.contains(&2), "decl line 2 highlighted: {hls:?}");
    assert!(lines.contains(&4), "use line 4 highlighted: {hls:?}");
    assert!(lines.contains(&6), "use line 6 highlighted: {hls:?}");
    let decl = hls.iter().find(|h| h.line == 2).unwrap();
    assert_eq!(decl.kind, 3, "declaration is Write: {decl:?}");
    assert!(
        hls.iter().filter(|h| h.line != 2).all(|h| h.kind == 2),
        "uses are Read: {hls:?}"
    );

    // Line 11 is the comment; lines 12 and 13 are `other`'s binding.
    assert!(
        !lines.contains(&11),
        "comment `count` NOT highlighted: {hls:?}"
    );
    assert!(
        !lines.contains(&12),
        "other()'s `count` decl NOT highlighted: {hls:?}"
    );
    assert!(
        !lines.contains(&13),
        "other()'s `count` use NOT highlighted: {hls:?}"
    );

    let hls2 = document_highlight(&mut client, &uri, 0, 0); // the `f` of `fn`
    assert!(
        hls2.is_empty(),
        "unresolved cursor yields empty (not word-match): {hls2:?}"
    );

    let _ = client.child.kill();
}

/// A `let` in a block ends with the block: after it, the name hovers and
/// highlights as the outer binding again.
#[test]
fn a_binding_ends_with_its_block() {
    let src = "fn main() -> Int64 {
    let x = 1
    if x > 0 {
        let x = \"s\"
        print(x)
    }
    return x
}
import { print } from \"std/io\"\n";
    let dir = std::env::temp_dir().join(format!("vyrn-lsp-block-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("block.vyrn");
    std::fs::write(&path, src).unwrap();
    let uri = file_uri(&path);
    let mut client = spawn_client();
    did_open(&mut client, &uri, "vyrn", src);

    let (l, c) = at(src, 7, "x");
    let hover = hover_value(&mut client, &uri, l, c).expect("hover on the outer `x`");
    assert!(hover.contains("let x: Int64"), "{hover}");
    let lines: Vec<u32> = (document_highlight(&mut client, &uri, l, c).iter())
        .map(|h| h.line)
        .collect();
    assert_eq!(lines, [2, 3, 7]);

    let _ = client.child.kill();
    let _ = std::fs::remove_dir_all(&dir);
}

/// The loader resolves both a relative and a `std/` import string.
#[test]
fn definition_on_import_path() {
    let dir = std::env::temp_dir().join(format!("vyrn-lsp-imp-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    // Not `get`: that name is reserved (the slot table's checked read).
    std::fs::write(
        dir.join("store.vyrn"),
        "export fn stored() -> Int64 { return 1 }\n",
    )
    .unwrap();
    let app = "\
import { stored } from \"./store\"
import { now } from \"std/time\"
fn main() -> Int64 { return stored() + now() }
";
    let app_path = dir.join("app.vyrn");
    std::fs::write(&app_path, app).unwrap();
    let uri = file_uri(&app_path);

    let mut client = spawn_client();
    did_open(&mut client, &uri, "vyrn", app);

    let (l, c) = at(app, 1, "./store");
    let store = definition_target(&mut client, &uri, l, c).expect("definition on ./store");
    assert!(
        store.ends_with("/store.vyrn"),
        "./store → sibling store.vyrn: {store}"
    );

    let (l, c) = at(app, 2, "std/time");
    let stdt = definition_target(&mut client, &uri, l, c).expect("definition on std/time");
    assert!(
        stdt.replace('\\', "/").ends_with("std/time.vyrn"),
        "std/time → std file: {stdt}"
    );

    // Off an import string, identifier definition still answers.
    let (l, c) = at(app, 3, "stored");
    let g = definition_target(&mut client, &uri, l, c).expect("definition on stored() call");
    assert!(
        g.ends_with("/store.vyrn"),
        "stored() → its imported decl in store.vyrn: {g}"
    );

    let _ = client.child.kill();
}

/// The link an import path answers spans the whole path, quotes excluded, so
/// the editor underlines it as one link: a plain path, a `std/` path and a
/// generator's argument.
#[test]
fn an_import_path_links_as_one_span() {
    let app = "import { components } from \"std/vyx\"\n\
        import { row } from components(\"./comp\")\n\
        fn main() -> Int64 { return 0 }\n";
    let row = "<template>\n<li>x</li>\n</template>\n";
    let dir = input_scratch(app, &[("comp/Row.vyx", row)]);
    let uri = file_uri(&dir.join("app.vyrn"));
    let mut client = spawn_client();
    did_open(&mut client, &uri, "vyrn", app);
    for (line, path) in [(1, "std/vyx"), (2, "./comp")] {
        let (l, c) = at(app, line, path);
        let id = serde_json::json!(format!("link{line}"));
        client.send(&serde_json::json!({
            "jsonrpc": "2.0", "id": id, "method": "textDocument/definition",
            "params": { "textDocument": { "uri": uri }, "position": { "line": l, "character": c + 3 } }
        }));
        let resp = client.read_response(&id);
        let origin = &resp["result"][0]["originSelectionRange"];
        let len = path.len() as u32;
        assert_eq!(
            (&origin["start"]["character"], &origin["end"]["character"]),
            (&serde_json::json!(c), &serde_json::json!(c + len)),
            "{path}: {resp}"
        );
    }
    let _ = client.child.kill();
    let _ = std::fs::remove_dir_all(&dir);
}

/// Both the binding and every `ns.` qualifier, never `type`. A theme
/// may still colour `namespace` like `type`.
#[test]
fn namespace_binding_classifies_as_namespace() {
    let dir = std::env::temp_dir().join(format!("vyrn-lsp-ns-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("lib.vyrn"),
        "export fn ping() -> Int64 { return 1 }\n",
    )
    .unwrap();
    let app = "\
import * as store from \"./lib\"
fn main() -> Int64 { return store.ping() }
";
    let app_path = dir.join("app.vyrn");
    std::fs::write(&app_path, app).unwrap();
    let uri = file_uri(&app_path);

    let mut client = spawn_client();
    did_open(&mut client, &uri, "vyrn", app);
    let toks = semantic_tokens_full(&mut client, &uri);

    let (l, c) = at(app, 1, "store");
    assert_eq!(
        kind_at(&toks, l, c),
        Some("namespace"),
        "import binding → namespace: {toks:?}"
    );
    let (l, c) = at(app, 2, "store");
    assert_eq!(
        kind_at(&toks, l, c),
        Some("namespace"),
        "ns qualifier → namespace: {toks:?}"
    );

    let _ = client.child.kill();
}

/// Beneath the signature, for a local and for an imported declaration.
#[test]
fn doc_comment_renders_in_hover() {
    let dir = std::env::temp_dir().join(format!("vyrn-lsp-51doc-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("lib.vyrn"),
        "/// Adds one. A parity citizen: pure.\nexport fn bump(n: Int64) -> Int64 { return n + 1 }\n",
    )
    .unwrap();
    let app = "\
import { bump } from \"./lib\"
/// The entry point, documented.
fn main() -> Int64 { return bump(1) }
";
    let app_path = dir.join("app.vyrn");
    std::fs::write(&app_path, app).unwrap();
    let uri = file_uri(&app_path);

    let mut client = spawn_client();
    did_open(&mut client, &uri, "vyrn", app);

    let (l, c) = at(app, 3, "bump(1)");
    let h = hover_value(&mut client, &uri, l, c).expect("hover on imported fn");
    // Fenced as ```vyrn so the editor highlights it with the extension's
    // grammar (`fence_signature`).
    assert!(
        h.starts_with("```vyrn\nfn bump(n: Int64) -> Int64\n```"),
        "fenced signature first: {h}"
    );
    assert!(
        h.contains("Adds one. A parity citizen: pure."),
        "imported doc rendered: {h}"
    );

    let (l, c) = at(app, 3, "main");
    let h = hover_value(&mut client, &uri, l, c).expect("hover on own fn");
    assert!(
        h.contains("The entry point, documented."),
        "own-module doc rendered: {h}"
    );

    let _ = client.child.kill();
}

/// A namespace over a generated module resolves its members, and the generated
/// `///` doc is the translation.
#[test]
fn generated_namespace_member_hover_shows_translation() {
    let dir = std::env::temp_dir().join(format!("vyrn-lsp-51i18n-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("strings")).unwrap();
    std::fs::write(
        dir.join("strings/en.json"),
        "{ \"app\": { \"tagline\": \"Paste text, get a short link.\" } }",
    )
    .unwrap();
    let app = "\
import { i18n } from \"std/i18n\"
import * as t from i18n(\"./strings\")
fn main() -> Int64 { let s = t.appTagline() return 0 }
";
    let app_path = dir.join("app.vyrn");
    std::fs::write(&app_path, app).unwrap();
    let uri = file_uri(&app_path);

    let mut client = spawn_client();
    did_open(&mut client, &uri, "vyrn", app);

    let (l, c) = at(app, 3, "appTagline");
    let h = hover_value(&mut client, &uri, l, c).expect("hover on generated ns member");
    assert!(
        h.contains("fn appTagline(locale: Locale = locale(..)) -> String"),
        "member signature: {h}"
    );
    assert!(
        h.contains("Paste text, get a short link."),
        "translation as doc: {h}"
    );
    assert!(h.contains("via namespace `t`"), "notes the namespace: {h}");

    let _ = client.child.kill();
}

/// After the `.` a hover shows the field; on the receiver it shows the record's
/// shape, not only its name.
#[test]
fn member_and_structure_hover_in_vyx_template() {
    let dir = vyx_scratch("hover51", VYX_OK);
    let mut client = spawn_client();
    let app_uri = file_uri(&dir.join("app.vyrn"));
    let vyx_uri = file_uri(&dir.join("comp/Widget.vyx"));
    did_open(&mut client, &app_uri, "vyrn", VYX_APP);
    let _ = read_diags_for(&mut client, "Widget.vyx");
    did_open(&mut client, &vyx_uri, "vyx", VYX_OK);

    // `<li>{{ item.title }}` on line 6: `item` at char 7, `title` from 12.
    let h = hover_value(&mut client, &vyx_uri, 5, 13).expect("member hover in a .vyx template");
    assert!(h.contains("title: String"), "the field's type: {h}");

    let h = hover_value(&mut client, &vyx_uri, 5, 7).expect("receiver hover");
    assert!(h.contains("item: Row"), "the value's type: {h}");
    assert!(
        h.contains("type Row = { title: String }"),
        "the record's shape: {h}"
    );

    let _ = client.child.kill();
}

#[test]
fn class_hover_and_completion_agree_on_the_token_under_the_cursor() {
    let (mut client, uri) = open_themed();

    // `class="bg-brand-500 md:hover:bg-brand-600"`.
    let (l, c) = pos_after(THEMED_VYX, "bg-brand-5");
    let h = hover_value(&mut client, &uri, l, c).expect("hover on the first class");
    assert!(
        h.contains("`bg-brand-500`"),
        "the token under the cursor: {h}"
    );
    assert!(
        !h.contains("md:hover:"),
        "not the LAST token on the line: {h}"
    );

    let (l2, c2) = pos_after(THEMED_VYX, "md:hover:bg-brand-6");
    let h2 = hover_value(&mut client, &uri, l2, c2).expect("hover on the second class");
    assert!(
        h2.contains("`md:hover:bg-brand-600`"),
        "the variant token: {h2}"
    );

    let id = serde_json::json!("cls");
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "id": id, "method": "textDocument/completion",
        "params": { "textDocument": { "uri": uri }, "position": { "line": l2, "character": c2 } }
    }));
    let resp = client.read_response(&id);
    let items = resp
        .get("result")
        .and_then(|r| r.as_array())
        .cloned()
        .unwrap_or_default();
    let item = items
        .iter()
        .find(|i| i.get("label").and_then(|s| s.as_str()) == Some("md:hover:bg-brand-600"))
        .expect("the variant class is offered");
    let start = item
        .pointer("/textEdit/range/start/character")
        .and_then(|v| v.as_u64())
        .expect("a replace range");
    let end = item
        .pointer("/textEdit/range/end/character")
        .and_then(|v| v.as_u64())
        .unwrap();
    let tok_start = (c2 as u64) - ("md:hover:bg-brand-6".len() as u64);
    assert_eq!(
        start, tok_start,
        "completion replaces from the token start: {item}"
    );
    assert_eq!(end, c2 as u64, "…up to the cursor: {item}");

    let _ = client.child.kill();
}

/// `book-card` is safelisted and app-styled; `no-style` is safelisted only.
const STYLED_THEME: &str = "{ \"colors\": { \"brand\": { \"500\": \"#4f46e5\" } },\n\
  \"spacing\": { \"2\": \"0.5rem\" },\n\
  \"safelist\": [\"book-card\", \"no-style\"] }";

const STYLED_APP: &str = "import { components } from \"std/vyx\"\n\
    import { widget } from components(\"./comp\", \"\", \"./theme.json\")\n\
    fn main() -> Int64 { return 0 }\n";

const STYLED_VYX: &str = "<script>\n\
    props { x: String }\n\
    </script>\n\
    <template>\n\
    <div class=\"book-card\"><span class=\"no-style\">{{ x }}</span><p class=\"bg-brand-500\">{{ x }}</p></div>\n\
    </template>\n";

/// Links the app's stylesheet, which the editor reads as a global source.
const STYLED_LAYOUT: &str = "<script>\nimport { Head, stylesheet } from \"std/web/pages\"\nexport fn head() -> Head {\n    return Head { title: None, root: [], nodes: [stylesheet(\"/app.css\")] }\n}\n</script>\n\
    <template>\n<div><slot/></div>\n</template>\n";

/// `.book-card-x` and `.book-cards` must not match `book-card`; the descendant
/// and `:hover` rules must.
const STYLED_CSS: &str = ".book-card-x { color: red; }\n\
.book-cards { color: blue; }\n\
li.list .book-card {\n  padding: 2px;\n}\n\
.book-card:hover { color: green; }\n";

/// No glob of the manifest names it, so its rules are never shown.
const STYLED_DECOY_CSS: &str = ".book-card { content: \"DECOYRULE\"; }\n";

fn styled_scratch() -> std::path::PathBuf {
    let n = SCRATCH_COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("vyrn_lsp_styled_{}_{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("comp")).unwrap();
    std::fs::create_dir_all(dir.join("public")).unwrap();
    std::fs::create_dir_all(dir.join("routes")).unwrap();
    std::fs::write(dir.join("comp/Widget.vyx"), STYLED_VYX).unwrap();
    std::fs::write(dir.join("routes/layout.vyx"), STYLED_LAYOUT).unwrap();
    std::fs::write(dir.join("app.vyrn"), STYLED_APP).unwrap();
    std::fs::write(dir.join("theme.json"), STYLED_THEME).unwrap();
    std::fs::write(
        dir.join("vyrn.von"),
        r#"import type { Project } from "std/project"
Project { stylesheets: ["**/app*.css"] }
"#,
    )
    .unwrap();
    std::fs::write(dir.join("public/app.css"), STYLED_CSS).unwrap();
    std::fs::write(dir.join("public/decoy.css"), STYLED_DECOY_CSS).unwrap();
    dir
}

fn open_styled() -> (LspClient, String) {
    open_styled_in(styled_scratch())
}

fn open_styled_in(dir: std::path::PathBuf) -> (LspClient, String) {
    let mut client = spawn_client();
    let app_uri = file_uri(&dir.join("app.vyrn"));
    did_open(&mut client, &app_uri, "vyrn", STYLED_APP);
    let _ = read_diags_for(&mut client, "Widget.vyx");
    let vyx_uri = file_uri(&dir.join("comp/Widget.vyx"));
    did_open(&mut client, &vyx_uri, "vyx", STYLED_VYX);
    (client, vyx_uri)
}

/// The "safelisted (app-styled)" line stays and the app's rules follow with
/// `file:line`.
#[test]
fn safelisted_hover_shows_the_apps_own_css() {
    let (mut client, uri) = open_styled();
    let (l, c) = pos_after(STYLED_VYX, "book-car");
    let v = hover_value(&mut client, &uri, l, c).expect("hover on safelisted class");
    assert!(
        v.contains("safelisted (app-styled)"),
        "keeps the safelisted line: {v}"
    );
    assert!(
        v.contains("li.list .book-card"),
        "descendant rule shown: {v}"
    );
    assert!(v.contains("padding: 2px"), "rule body verbatim: {v}");
    assert!(v.contains(".book-card:hover"), "the :hover rule too: {v}");
    assert!(
        v.contains("public/app.css:3"),
        "declared sheet + 1-based line: {v}"
    );
    assert!(
        !v.contains("book-card-x"),
        "`.book-card-x` must not match: {v}"
    );
    assert!(
        !v.contains("book-cards"),
        "`.book-cards` must not match: {v}"
    );
    assert!(
        !v.contains("DECOYRULE"),
        "undeclared stylesheet not consulted: {v}"
    );
    let _ = client.child.kill();
}

/// Without a `stylesheets` key the sheet a layout links is still read, and a
/// file neither names stays unread.
#[test]
fn a_sheet_a_layout_links_hovers_without_the_key() {
    let dir = styled_scratch();
    std::fs::write(
        dir.join("vyrn.von"),
        r#"import type { Project } from "std/project"
Project {}
"#,
    )
    .unwrap();
    let (mut client, uri) = open_styled_in(dir);
    let (l, c) = pos_after(STYLED_VYX, "book-car");
    let v = hover_value(&mut client, &uri, l, c).expect("hover on safelisted class");
    assert!(v.contains("li.list .book-card"), "{v}");
    assert!(v.contains("— global public/app.css:3"), "{v}");
    assert!(!v.contains("DECOYRULE"), "{v}");
    let _ = client.child.kill();
}

#[test]
fn safelisted_without_a_rule_is_unchanged() {
    let (mut client, uri) = open_styled();
    let (l, c) = pos_after(STYLED_VYX, "no-sty");
    let v = hover_value(&mut client, &uri, l, c).expect("hover on safelisted class");
    assert_eq!(
        v, "**`no-style`** — safelisted (app-styled)",
        "unchanged: {v}"
    );
    let _ = client.child.kill();
}

/// A utility class hovers with its generated rule and no app-CSS block.
#[test]
fn utility_hover_is_unchanged() {
    let (mut client, uri) = open_styled();
    let (l, c) = pos_after(STYLED_VYX, "bg-brand-5");
    let v = hover_value(&mut client, &uri, l, c).expect("hover on utility class");
    assert!(
        v.contains("`UtilityClasses` utility class"),
        "utility hover: {v}"
    );
    assert!(v.contains("background-color:#4f46e5"), "generated CSS: {v}");
    assert!(!v.contains("app.css"), "no app-CSS block appended: {v}");
    let _ = client.child.kill();
}

/// A broken `vyrn"..."` skeleton is a parse diagnostic in the generator's file
/// at the literal's line, opened under the URI form VS Code sends
/// (`file:///c%3A/...`, drive lower-cased and percent-encoded).
#[test]
fn broken_skeleton_publishes_in_the_generator_file() {
    let n = SCRATCH_COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("vyrn_lsp_skeleton_{}_{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    // `type Query {` is GraphQL, not Vyrn, so the skeleton parses in no mode.
    let gen = "export gen fn mk(name: String) -> Code {\n\
               let body = vyrn\"\"\"\n\
               type Query {\n\
               }\"\"\"\n\
               return body\n\
               }\n";
    let gen_path = dir.join("gen.vyrn");
    std::fs::write(&gen_path, gen).unwrap();

    let raw = gen_path.to_string_lossy().replace('\\', "/");
    let uri = if raw.len() > 2 && raw.as_bytes()[1] == b':' {
        let drive = raw[..1].to_lowercase();
        format!("file:///{drive}%3A{}", &raw[2..])
    } else {
        format!("file://{raw}")
    };

    let mut client = spawn_client();
    did_open(&mut client, &uri, "vyrn", gen);
    let note = read_nonempty_diags_for(&mut client, "gen.vyrn");
    let diags = note
        .pointer("/params/diagnostics")
        .and_then(|d| d.as_array())
        .expect("diags");
    let msg = diags[0]
        .get("message")
        .and_then(|m| m.as_str())
        .unwrap_or("");
    assert!(
        msg.contains("skeleton does not parse"),
        "skeleton message: {msg}"
    );
    // The literal's content starts on 1-based line 3.
    let line = diags[0]
        .pointer("/range/start/line")
        .and_then(|l| l.as_i64());
    assert_eq!(line, Some(2), "reported at the literal's line: {note}");
    let _ = client.child.kill();
}

/// Asks `vyrn/isDevEntry`: does the document import `std/web/rpc` and call
/// `rpcServer(...)`? The extension shows its "Run dev server" CodeLens on a yes.
fn query_is_dev_entry(client: &mut LspClient, uri: &str, id: u64) -> bool {
    let req_id = serde_json::json!(id);
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "id": req_id, "method": "vyrn/isDevEntry",
        "params": { "textDocument": { "uri": uri } }
    }));
    let resp = client.read_response(&req_id);
    assert!(resp.get("error").is_none(), "isDevEntry errored: {resp}");
    resp.get("result")
        .and_then(|r| r.as_bool())
        .expect("isDevEntry result is a bool")
}

#[test]
fn is_dev_entry_positive_and_negative() {
    let mut client = spawn_client();

    let server_src = "import { rpcServer } from \"std/web/rpc\"\n\
        import { rpcHandle } from rpcServer(\"./contract\")\n\
        fn handle(req: Request) -> Response { return rpcHandle(req) }\n\
        import { Request, Response } from \"std/http\"\n";
    let server_uri = "file:///n%3A/lang/scratch/server.vyrn";
    did_open(&mut client, server_uri, "vyrn", server_src);
    assert!(
        query_is_dev_entry(&mut client, server_uri, 900),
        "a serve-calling root is a dev entry"
    );

    let client_src = "import { rpcClient } from \"std/web/rpc\"\n\
        import * as api from rpcClient(\"./contract\")\n\
        fn main() -> Int64 { return 0 }\n";
    let client_uri = "file:///n%3A/lang/scratch/client.vyrn";
    did_open(&mut client, client_uri, "vyrn", client_src);
    assert!(
        !query_is_dev_entry(&mut client, client_uri, 901),
        "an rpc client is NOT a dev entry"
    );

    let lib_src =
        "fn main() -> Int64 { print(\"hi\") return 0 }\nimport { print } from \"std/io\"\n";
    let lib_uri = "file:///n%3A/lang/scratch/lib.vyrn";
    did_open(&mut client, lib_uri, "vyrn", lib_src);
    assert!(
        !query_is_dev_entry(&mut client, lib_uri, 902),
        "a plain module is NOT a dev entry"
    );

    // Unopened files, which the handler reads from disk.
    for (rel, expect) in [
        ("bin/server.vyrn", true),
        ("shelf/server.vyrn", true),
        ("vlog.vyrn", false),
        ("bin/client/boot.vyrn", false),
    ] {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples")
            .join(rel);
        let uri = file_uri(&path);
        let got = query_is_dev_entry(&mut client, &uri, 910);
        assert_eq!(got, expect, "isDevEntry({rel}) should be {expect}");
    }

    let _ = client.child.kill();
}

/// Emits one warning report anchored at `legacy.vyrn:2:1`. No std generator
/// emits warnings, so the channel's fixture is synthetic.
const WARN_GEN: &str = "import { report, Severity, Warning } from \"std/generator/diagnostics\"\n\
    export gen fn legacy(path: String) -> Code {\n    \
    return report(Warning, path, 2, 1, \"`fn old` is deprecated — write `fn new` instead\") +\n        \
    vyrn\"export fn greeting() -> String {\n    return \\\"hi\\\"\n}\n\"\n}\n";

const WARN_LEGACY: &str = "// A module on the old form.\nfn old() -> Int64 {\n    return 1\n}\n";

const WARN_APP: &str = "import { legacy } from \"./gen\"\n\
    import { greeting } from legacy(\"./legacy.vyrn\")\n\
    fn main() -> Int64 { print(greeting()) return 0 }\nimport { print } from \"std/io\"\n";

/// Into the buffer and line its origin names, with warning severity, on a
/// project that compiles.
#[test]
fn a_generator_warning_publishes_into_the_input_buffer() {
    let n = SCRATCH_COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("vyrn_lsp_genwarn_{}_{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("gen.vyrn"), WARN_GEN).unwrap();
    std::fs::write(dir.join("legacy.vyrn"), WARN_LEGACY).unwrap();
    std::fs::write(dir.join("app.vyrn"), WARN_APP).unwrap();

    let mut client = spawn_client();
    did_open(
        &mut client,
        &file_uri(&dir.join("app.vyrn")),
        "vyrn",
        WARN_APP,
    );

    let note = read_diags_for(&mut client, "legacy.vyrn");
    let diags = note
        .pointer("/params/diagnostics")
        .and_then(|d| d.as_array())
        .expect("diags array");
    assert_eq!(diags.len(), 1, "one deprecation: {note}");
    let d0 = &diags[0];
    // 2 is DiagnosticSeverity.Warning.
    assert_eq!(
        d0.get("severity").and_then(|s| s.as_i64()),
        Some(2),
        "warning severity: {note}"
    );
    let msg = d0.get("message").and_then(|m| m.as_str()).unwrap_or("");
    assert!(
        msg.contains("`fn old` is deprecated"),
        "carries the notice: {msg}"
    );
    assert_eq!(
        d0.pointer("/range/start/line").and_then(|l| l.as_i64()),
        Some(1),
        "line: {note}"
    );

    let _ = client.child.kill();
}

// Contract members in the editor. These drive the real server over
// stdio because editor behaviour that passed unit tests has twice done nothing
// in the editor.

/// Nothing says `routes/` holds pages: the LSP learns it from the `pages`
/// import.
const CONTRACT_APP: &str = "import { pages } from \"std/web/pages\"\n\
    import { components } from \"std/vyx\"\n\
    import { route } from pages(\"./routes\")\n\
    import { widget } from components(\"./widgets\")\n\
    fn main() -> Int64 { return 0 }\n";

const CONTRACT_MANIFEST: &str = r#"import type { Project } from "std/project"
Project { main: "app.vyrn" }
"#;

/// Declares `head` and lacks `data`, so completion has one member to offer and
/// one to drop.
const CONTRACT_PAGE: &str = "<script>\n\
    import { Head, noHead } from \"std/web/pages\"\n\
    export fn head() -> Head {\n    return noHead()\n}\n\
    \n\
    </script>\n\
    <template>\n<h1>home</h1>\n</template>\n";

/// A layout is in no role, so the editor offers it no members.
const CONTRACT_LAYOUT: &str = "<script>\n\
    import { Head, stylesheet } from \"std/web/pages\"\nexport fn head() -> Head {\n    return Head { title: None, root: [], nodes: [stylesheet(\"/s.css\")] }\n}\n\
    \n\
    </script>\n\
    <template>\n<div><slot/></div>\n</template>\n";

/// A `.vyrn` page whose `dta` is a near miss of `data`.
const CONTRACT_TYPO_PAGE: &str = "import { Query, query } from \"std/web/pages\"\n\
    \n\
    export fn dta() -> Query<Int64> {\n    return query(one)\n}\n\
    \n\
    fn one() -> Int64 {\n    return 1\n}\n";

fn contract_scratch(tag: &str) -> std::path::PathBuf {
    let n = SCRATCH_COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("vyrn_lsp_m4_{tag}_{}_{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("routes")).unwrap();
    std::fs::create_dir_all(dir.join("widgets")).unwrap();
    std::fs::write(dir.join("vyrn.von"), CONTRACT_MANIFEST).unwrap();
    std::fs::write(dir.join("app.vyrn"), CONTRACT_APP).unwrap();
    std::fs::write(dir.join("routes/index.vyx"), CONTRACT_PAGE).unwrap();
    std::fs::write(dir.join("routes/layout.vyx"), CONTRACT_LAYOUT).unwrap();
    std::fs::write(dir.join("routes/typo.vyrn"), CONTRACT_TYPO_PAGE).unwrap();
    dir
}

/// Every completion item at `(line, ch)`, as raw JSON.
fn completion_items(
    client: &mut LspClient,
    uri: &str,
    line: u32,
    ch: u32,
) -> Vec<serde_json::Value> {
    let mut ids = Ids::new();
    let id = ids.next();
    client.send(&serde_json::json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": "textDocument/completion",
        "params": {
            "textDocument": { "uri": uri },
            "position": { "line": line, "character": ch }
        }
    }));
    let resp = client.read_response(&id);
    resp.get("result")
        .and_then(|r| r.as_array())
        .cloned()
        .unwrap_or_default()
}

fn code_actions(
    client: &mut LspClient,
    uri: &str,
    line: u32,
    start: u32,
    end: u32,
) -> Vec<serde_json::Value> {
    let mut ids = Ids::new();
    let id = ids.next();
    client.send(&serde_json::json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": "textDocument/codeAction",
        "params": {
            "textDocument": { "uri": uri },
            "range": {
                "start": { "line": line, "character": start },
                "end": { "line": line, "character": end }
            },
            "context": { "diagnostics": [] }
        }
    }));
    let resp = client.read_response(&id);
    resp.get("result")
        .and_then(|r| r.as_array())
        .cloned()
        .unwrap_or_default()
}

/// An `if` chain is offered as a `match` on the lines of its tests, where the type takes one.
#[test]
fn an_if_chain_turns_into_a_match() {
    let src = "fn name(n: Int64) -> Int64 {\n    let s = \"é\"\n    if n == 1 {\n        return 10\n    }\n    \
               if n >= 2 && n <= 4 {\n        return 20\n    }\n    if n == 5 {\n        return s.length\n    }\n    return 0\n}\n\n\
               type Digit = Int64 where value >= 0 && value <= 9\n\nfn half(x: Digit) -> Int64 {\n    if x == 1 { return 1 }\n    if x == 2 { return 2 }\n    \
               if x == 12 { return 3 }\n    return 0\n}\n";
    let mut client = spawn_client();
    let uri = "file:///if/chain.vyrn";
    did_open(&mut client, uri, "vyrn", src);
    let found = code_actions(&mut client, uri, 5, 4, 4);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0]["title"], "Turn into `match n`");
    assert_eq!(found[0]["kind"], "refactor.rewrite");
    assert!(found[0].get("diagnostics").is_none());
    let edit = &found[0]["edit"]["changes"][uri][0];
    assert_eq!(
        edit["range"]["start"],
        serde_json::json!({ "line": 2, "character": 4 })
    );
    assert_eq!(
        edit["range"]["end"],
        serde_json::json!({ "line": 11, "character": 12 })
    );
    let want = "return match n {\n        1 => 10,\n        2..=4 => 20,\n        5 => s.length,\n        _ => 0,\n    }";
    assert_eq!(edit["newText"], want);
    // A line of a branch's body, and a chain with a value the type rules out, which a
    // comparison takes and a pattern does not.
    assert!(code_actions(&mut client, uri, 3, 8, 8).is_empty());
    assert!(code_actions(&mut client, uri, 19, 4, 4).is_empty());
    let _ = client.child.kill();
}

/// The capability has to be advertised or VS Code never asks.
#[test]
fn code_action_capability_is_advertised() {
    let mut client = LspClient::spawn().expect("spawn");
    let id = serde_json::json!(1);
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "id": id, "method": "initialize",
        "params": { "capabilities": {}, "processId": null }
    }));
    let resp = client.read_response(&id);
    let caps = resp.pointer("/result/capabilities").expect("capabilities");
    assert_eq!(
        caps.get("codeActionProvider"),
        Some(&serde_json::json!(true)),
        "codeActionProvider advertised: {caps}"
    );
    let _ = client.child.kill();
}

/// At module scope, as snippets that insert the full declaration and carry the
/// member's doc; a member the page already wrote is not offered.
#[test]
fn completion_offers_contract_members_in_a_vyx_page() {
    let dir = contract_scratch("comp");
    let mut client = spawn_client();
    let page_uri = file_uri(&dir.join("routes/index.vyx"));
    did_open(
        &mut client,
        &file_uri(&dir.join("app.vyrn")),
        "vyrn",
        CONTRACT_APP,
    );
    did_open(&mut client, &page_uri, "vyx", CONTRACT_PAGE);

    // 0-based line 5: the blank line after head's body, at module scope.
    let items = completion_items(&mut client, &page_uri, 5, 0);
    let snippets: Vec<&str> = items
        .iter()
        .filter_map(|i| i.get("insertText").and_then(|t| t.as_str()))
        .collect();
    assert!(
        snippets.contains(&"export fn data() -> Query<T> {\n    return $0\n}"),
        "the blocking data shape inserts its whole declaration: {snippets:?}"
    );
    assert!(
        snippets.contains(&"export fn data() -> Lazy<T> {\n    return $0\n}"),
        "and so does the lazy one — a multi-shape member offers its shapes: {snippets:?}"
    );
    assert!(
        snippets.iter().any(|s| s.contains("ParamQuery<P, T>"))
            && snippets.iter().any(|s| s.contains("ParamLazy<P, T>")),
        "all four `data` shapes: {snippets:?}"
    );
    assert!(
        !snippets.iter().any(|s| s.starts_with("export fn head")),
        "`head` is already written, so it is not offered again: {snippets:?}"
    );
    // The `<template>` writes `page`; a snippet would collide with the
    // generated export.
    assert!(
        !snippets.iter().any(|s| s.starts_with("export fn page")),
        "the template already wrote the page: {snippets:?}"
    );
    assert!(
        snippets.iter().any(|s| s.starts_with("export fn respond")),
        "`respond` is the alternative to a view and no template writes one: {snippets:?}"
    );

    let data = items
        .iter()
        .find(|i| i.get("label").and_then(|l| l.as_str()) == Some("data"))
        .expect("a `data` item");
    // 2 is InsertTextFormat.Snippet; without it VS Code inserts the tabstops
    // as text.
    assert_eq!(
        data.get("insertTextFormat").and_then(|f| f.as_i64()),
        Some(2)
    );
    let detail = data.get("detail").and_then(|d| d.as_str()).unwrap_or("");
    assert!(
        detail.contains("contract `Page` (std/web/pages)"),
        "detail names the contract: {detail}"
    );
    let doc = data
        .pointer("/documentation/value")
        .and_then(|d| d.as_str())
        .unwrap_or("");
    assert!(
        doc.contains("data, resolved before render"),
        "the /// doc rides along: {doc:?}"
    );

    let ordinary = items
        .iter()
        .find(|i| i.get("insertText").is_none())
        .and_then(|i| {
            i.get("sortText")
                .and_then(|s| s.as_str())
                .map(|s| s.to_string())
        });
    if let Some(o) = ordinary {
        let s = data.get("sortText").and_then(|s| s.as_str()).unwrap_or("z");
        assert!(s < o.as_str(), "contract members sort first: {s} vs {o}");
    }
    let _ = client.child.kill();
}

/// A layout has no contract.
#[test]
fn completion_offers_nothing_in_a_layout() {
    let dir = contract_scratch("layout");
    let mut client = spawn_client();
    let layout_uri = file_uri(&dir.join("routes/layout.vyx"));
    did_open(
        &mut client,
        &file_uri(&dir.join("app.vyrn")),
        "vyrn",
        CONTRACT_APP,
    );
    did_open(&mut client, &layout_uri, "vyx", CONTRACT_LAYOUT);

    // 0-based line 4: the blank line after the head block.
    let items = completion_items(&mut client, &layout_uri, 4, 0);
    let labels: Vec<&str> = items
        .iter()
        .filter_map(|i| i.get("label").and_then(|l| l.as_str()))
        .collect();
    assert!(
        !labels.contains(&"data"),
        "a layout is not a page: {labels:?}"
    );
    assert!(
        items.iter().all(|i| i.get("insertText").is_none()),
        "no contract snippets in a layout: {items:?}"
    );
    let _ = client.child.kill();
}

/// A contract member is a declaration, and `export fn` is invalid in a body.
#[test]
fn completion_does_not_fire_inside_a_body() {
    let dir = contract_scratch("body");
    let mut client = spawn_client();
    let page_uri = file_uri(&dir.join("routes/index.vyx"));
    did_open(
        &mut client,
        &file_uri(&dir.join("app.vyrn")),
        "vyrn",
        CONTRACT_APP,
    );
    did_open(&mut client, &page_uri, "vyx", CONTRACT_PAGE);

    // 0-based line 3 is `    return noHead()`.
    let items = completion_items(&mut client, &page_uri, 3, 4);
    assert!(
        items.iter().all(|i| i.get("insertText").is_none()),
        "no declaration snippets inside a body: {items:?}"
    );
    let _ = client.child.kill();
}

#[test]
fn hover_names_the_contract() {
    let dir = contract_scratch("hover");
    let mut client = spawn_client();
    let page_uri = file_uri(&dir.join("routes/index.vyx"));
    did_open(
        &mut client,
        &file_uri(&dir.join("app.vyrn")),
        "vyrn",
        CONTRACT_APP,
    );
    did_open(&mut client, &page_uri, "vyx", CONTRACT_PAGE);

    // 0-based line 2 is `export fn head() -> Head {`; `head` starts at char 10.
    let h = hover_value(&mut client, &page_uri, 2, 11).expect("hover on `head`");
    assert!(
        h.contains("member of contract `Page` (std/web/pages)"),
        "names the contract:\n{h}"
    );
    assert!(h.contains("fn() -> Head"), "names the type:\n{h}");
    assert!(
        h.contains("head takes what the view takes"),
        "carries the /// doc:\n{h}"
    );
    let _ = client.child.kill();
}

/// Lands on the member in `std/web/pages.vyrn`, not the file top.
#[test]
fn definition_jumps_into_the_contract() {
    let dir = contract_scratch("def");
    let mut client = spawn_client();
    let page_uri = file_uri(&dir.join("routes/index.vyx"));
    did_open(
        &mut client,
        &file_uri(&dir.join("app.vyrn")),
        "vyrn",
        CONTRACT_APP,
    );
    did_open(&mut client, &page_uri, "vyx", CONTRACT_PAGE);

    let mut ids = Ids::new();
    let id = ids.next();
    client.send(&serde_json::json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": "textDocument/definition",
        "params": {
            "textDocument": { "uri": page_uri },
            "position": { "line": 2, "character": 11 }
        }
    }));
    let resp = client.read_response(&id);
    let loc = resp.get("result").expect("a definition");
    let target = loc.get("uri").and_then(|u| u.as_str()).unwrap_or("");
    assert!(
        target.ends_with("std/web/pages.vyrn"),
        "jumps into std/web/pages: {target}"
    );

    let line = loc
        .pointer("/range/start/line")
        .and_then(|l| l.as_i64())
        .unwrap() as usize;
    let start = loc
        .pointer("/range/start/character")
        .and_then(|c| c.as_i64())
        .unwrap() as usize;
    let end = loc
        .pointer("/range/end/character")
        .and_then(|c| c.as_i64())
        .unwrap() as usize;
    let std_ui = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../std/web/pages.vyrn"
    ))
    .expect("std/web/pages.vyrn");
    let text = std_ui.lines().nth(line).expect("the declaration line");
    let name: String = text.chars().skip(start).take(end - start).collect();
    assert_eq!(name, "head", "lands on the member name, on {text:?}");
    let _ = client.child.kill();
}

/// The edit replaces exactly the misspelled name.
#[test]
fn code_action_renames_a_near_miss() {
    let dir = contract_scratch("fix");
    let mut client = spawn_client();
    let typo_uri = file_uri(&dir.join("routes/typo.vyrn"));
    did_open(
        &mut client,
        &file_uri(&dir.join("app.vyrn")),
        "vyrn",
        CONTRACT_APP,
    );
    did_open(&mut client, &typo_uri, "vyrn", CONTRACT_TYPO_PAGE);

    // 0-based line 2 is `export fn dta() -> Query<Int64> {`; `dta` is 10-13.
    let actions = code_actions(&mut client, &typo_uri, 2, 10, 13);
    assert_eq!(actions.len(), 1, "one quick-fix: {actions:?}");
    let a = &actions[0];
    let title = a.get("title").and_then(|t| t.as_str()).unwrap_or("");
    assert!(
        title.contains("Rename `dta` to `data`")
            && title.contains("contract `Page` (std/web/pages)"),
        "the title says what and why: {title}"
    );
    assert_eq!(a.get("kind").and_then(|k| k.as_str()), Some("quickfix"));
    let edits = a
        .pointer("/edit/changes")
        .and_then(|c| c.get(&typo_uri))
        .and_then(|e| e.as_array())
        .expect("an edit for this document");
    assert_eq!(edits.len(), 1);
    assert_eq!(
        edits[0].get("newText").and_then(|t| t.as_str()),
        Some("data")
    );
    assert_eq!(
        edits[0]
            .pointer("/range/start/line")
            .and_then(|l| l.as_i64()),
        Some(2)
    );
    assert_eq!(
        edits[0]
            .pointer("/range/start/character")
            .and_then(|c| c.as_i64()),
        Some(10)
    );
    assert_eq!(
        edits[0]
            .pointer("/range/end/character")
            .and_then(|c| c.as_i64()),
        Some(13)
    );

    assert!(code_actions(&mut client, &typo_uri, 5, 0, 0).is_empty());
    let _ = client.child.kill();
}

/// Completion offers the members at module scope; hover does not call a
/// non-member a member.
#[test]
fn a_vyrn_page_completes_without_misfiring() {
    let dir = contract_scratch("vyrnpage");
    let mut client = spawn_client();
    let typo_uri = file_uri(&dir.join("routes/typo.vyrn"));
    did_open(
        &mut client,
        &file_uri(&dir.join("app.vyrn")),
        "vyrn",
        CONTRACT_APP,
    );
    did_open(&mut client, &typo_uri, "vyrn", CONTRACT_TYPO_PAGE);

    // 0-based line 1: the blank line after the import.
    let items = completion_items(&mut client, &typo_uri, 1, 0);
    let snippets: Vec<&str> = items
        .iter()
        .filter_map(|i| i.get("insertText").and_then(|t| t.as_str()))
        .collect();
    assert!(
        snippets.iter().any(|s| s.starts_with("export fn head()")),
        "head is offered in a .vyrn page too: {snippets:?}"
    );
    assert!(
        snippets.iter().any(|s| s.starts_with("export fn data()")),
        "and data — `dta` is not it: {snippets:?}"
    );
    let h = hover_value(&mut client, &typo_uri, 2, 11).unwrap_or_default();
    assert!(
        !h.contains("member of contract"),
        "`dta` is not a member: {h}"
    );
    let _ = client.child.kill();
}

#[test]
fn a_module_outside_every_role_is_untouched() {
    let dir = contract_scratch("outside");
    let store = dir.join("store.vyrn");
    let src = "fn helper() -> Int64 {\n    return 1\n}\n\n";
    std::fs::write(&store, src).unwrap();
    let mut client = spawn_client();
    let uri = file_uri(&store);
    did_open(
        &mut client,
        &file_uri(&dir.join("app.vyrn")),
        "vyrn",
        CONTRACT_APP,
    );
    did_open(&mut client, &uri, "vyrn", src);

    let items = completion_items(&mut client, &uri, 3, 0);
    assert!(
        items.iter().all(|i| i.get("insertText").is_none()),
        "no contract snippets outside a role: {items:?}"
    );
    assert!(code_actions(&mut client, &uri, 0, 0, 10).is_empty());
    let _ = client.child.kill();
}

/// The `vyrn.von` `roles` key names a directory no generator call site names.
#[test]
fn manifest_roles_override_discovery() {
    let dir = contract_scratch("roles");
    std::fs::create_dir_all(dir.join("screens")).unwrap();
    std::fs::write(
        dir.join("vyrn.von"),
        r#"import type { Project } from "std/project"
Project {
    main: "app.vyrn",
    roles: ["screens": Role { module: "std/web/pages", contract: "Page" }],
}
"#,
    )
    .unwrap();
    let src = "import { Query } from \"std/web/pages\"\n\n";
    let screen = dir.join("screens/home.vyrn");
    std::fs::write(&screen, src).unwrap();

    let mut client = spawn_client();
    let uri = file_uri(&screen);
    did_open(
        &mut client,
        &file_uri(&dir.join("app.vyrn")),
        "vyrn",
        CONTRACT_APP,
    );
    did_open(&mut client, &uri, "vyrn", src);
    let items = completion_items(&mut client, &uri, 1, 0);
    let snippets: Vec<&str> = items
        .iter()
        .filter_map(|i| i.get("insertText").and_then(|t| t.as_str()))
        .collect();
    assert!(
        snippets.iter().any(|s| s.starts_with("export fn data()")),
        "the declared role governs `screens/`: {snippets:?}"
    );

    // An explicit `roles` key is the whole mapping, so discovery's `routes/`
    // is outside every role.
    let page_uri = file_uri(&dir.join("routes/index.vyx"));
    did_open(&mut client, &page_uri, "vyx", CONTRACT_PAGE);
    let items = completion_items(&mut client, &page_uri, 5, 0);
    assert!(
        items.iter().all(|i| i.get("insertText").is_none()),
        "declared roles replace discovery entirely: {items:?}"
    );
    let _ = client.child.kill();
}

/// Completion, hover, definition and quick-fix for a contract the app declares
/// itself: the server names no std contract.
#[test]
fn a_user_authored_contract_gets_the_same_editor_support() {
    let n = SCRATCH_COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("vyrn_lsp_m4_user_{}_{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("screens")).unwrap();

    let gen = "/// What a screen module may export.\n\
        export contract Screen {\n\
        \x20   /// The screen's title bar.\n\
        \x20   fn title() -> String = untitled()\n\
        \x20   /// The screen's pixel budget.\n\
        \x20   fn budget() -> Int64\n\
        }\n\
        \n\
        fn untitled() -> String {\n    return \"untitled\"\n}\n\
        \n\
        export gen fn screens(dir: String) -> Code {\n\
        \x20   return vyrn\"export fn mounted() -> Int64 {\\n    return 1\\n}\\n\"\n\
        }\n";
    let app = "import { screens } from \"./gen\"\n\
        import { mounted } from screens(\"./screens\")\n\
        fn main() -> Int64 { return mounted() }\n";
    // `titel` is one transposition from `title`.
    let screen = "export fn titel() -> String {\n    return \"home\"\n}\n\n";

    std::fs::write(
        dir.join("vyrn.von"),
        r#"import type { Project } from "std/project"
Project { main: "app.vyrn" }
"#,
    )
    .unwrap();
    std::fs::write(dir.join("gen.vyrn"), gen).unwrap();
    std::fs::write(dir.join("app.vyrn"), app).unwrap();
    std::fs::write(dir.join("screens/home.vyrn"), screen).unwrap();

    let mut client = spawn_client();
    let uri = file_uri(&dir.join("screens/home.vyrn"));
    did_open(&mut client, &file_uri(&dir.join("app.vyrn")), "vyrn", app);
    did_open(&mut client, &uri, "vyrn", screen);

    let items = completion_items(&mut client, &uri, 3, 0);
    let snippets: Vec<&str> = items
        .iter()
        .filter_map(|i| i.get("insertText").and_then(|t| t.as_str()))
        .collect();
    assert!(
        snippets.contains(&"export fn budget() -> Int64 {\n    return $0\n}"),
        "the required member: {snippets:?}"
    );
    assert!(
        snippets.contains(&"export fn title() -> String {\n    return $0\n}"),
        "the optional member: {snippets:?}"
    );
    let budget = items
        .iter()
        .find(|i| i.get("label").and_then(|l| l.as_str()) == Some("budget"))
        .expect("budget");
    let title = items
        .iter()
        .find(|i| i.get("label").and_then(|l| l.as_str()) == Some("title"))
        .expect("title");
    assert!(
        budget.get("sortText").and_then(|s| s.as_str())
            < title.get("sortText").and_then(|s| s.as_str()),
        "required sorts before optional: {items:?}"
    );
    assert!(budget
        .get("detail")
        .and_then(|d| d.as_str())
        .unwrap_or("")
        .contains("contract `Screen` (./gen)"));

    let actions = code_actions(&mut client, &uri, 0, 10, 15);
    assert_eq!(actions.len(), 1, "one quick-fix: {actions:?}");
    let title_text = actions[0]
        .get("title")
        .and_then(|t| t.as_str())
        .unwrap_or("");
    assert!(
        title_text.contains("Rename `titel` to `title`"),
        "the user's own did-you-mean: {title_text}"
    );

    let fixed = "export fn title() -> String {\n    return \"home\"\n}\n\n";
    client.send(&serde_json::json!({
        "jsonrpc": "2.0",
        "method": "textDocument/didChange",
        "params": {
            "textDocument": { "uri": uri, "version": 2 },
            "contentChanges": [ { "text": fixed } ]
        }
    }));
    let h = hover_value(&mut client, &uri, 0, 11).expect("hover on `title`");
    assert!(
        h.contains("member of contract `Screen` (./gen)"),
        "names the user's contract:\n{h}"
    );
    assert!(
        h.contains("The screen's title bar."),
        "carries the user's /// doc:\n{h}"
    );

    let mut ids = Ids::new();
    let id = ids.next();
    client.send(&serde_json::json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": "textDocument/definition",
        "params": {
            "textDocument": { "uri": uri },
            "position": { "line": 0, "character": 11 }
        }
    }));
    let resp = client.read_response(&id);
    let loc = resp.get("result").expect("a definition");
    assert!(
        loc.get("uri")
            .and_then(|u| u.as_str())
            .unwrap_or("")
            .ends_with("gen.vyrn"),
        "jumps into the user's own module: {loc}"
    );
    // `fn title()` is on 1-based line 4 of gen.vyrn.
    assert_eq!(
        loc.pointer("/range/start/line").and_then(|l| l.as_i64()),
        Some(3),
        "{loc}"
    );

    let _ = client.child.kill();
}

/// The server loads with the project's declared audiences, so the editor shows
/// the compiler's message as the import is typed.
#[test]
fn a_widening_import_squiggles_in_the_editor() {
    let dir = std::env::temp_dir().join(format!("vyrn-lsp-aud-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("server")).unwrap();
    std::fs::create_dir_all(dir.join("app")).unwrap();
    std::fs::write(
        dir.join("vyrn.von"),
        r#"import type { Project } from "std/project"
Project {
    main: "main.vyrn",
    audience: Audience { server: ["server"], client: ["client"], universal: ["app"] },
}
"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("server/store.vyrn"),
        "export fn secret() -> Int64 {\n    return 7\n}\n",
    )
    .unwrap();
    let page = dir.join("app/view.vyrn");
    let text = "import { secret } from \"../server/store\"\n\nexport fn view() -> Int64 {\n    return secret()\n}\n";
    std::fs::write(&page, text).unwrap();
    let uri = format!("file:///{}", page.to_string_lossy().replace('\\', "/"));

    let mut client = LspClient::spawn().expect("spawn vyrn-lsp");
    let init_id = serde_json::json!(1);
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "id": init_id, "method": "initialize",
        "params": { "capabilities": {}, "processId": null }
    }));
    let _ = client.read_response(&init_id);
    client.send(&serde_json::json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }));
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "method": "textDocument/didOpen",
        "params": { "textDocument": {
            "uri": uri.clone(), "languageId": "vyrn", "version": 1, "text": text
        } }
    }));
    let notif = client.read_notification("textDocument/publishDiagnostics");
    let diags = notif["params"]["diagnostics"].as_array().unwrap();
    let msg = diags
        .iter()
        .filter_map(|d| d["message"].as_str())
        .find(|m| m.contains("cannot import"))
        .unwrap_or_else(|| panic!("expected an audience diagnostic, got {diags:?}"));
    assert!(msg.contains("app/view.vyrn` is universal"), "{msg}");
    assert!(
        msg.contains("`server/store.vyrn`, which is server-only"),
        "{msg}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

/// The `impl` repeats no doc, so a call through it must show the protocol's.
const PROTOCOL_DOC_SRC: &str = "type Route = { ok: Bool }\n\
protocol Policy {\n\
    /// `Cache-Control: max-age=N` on a successful answer.\n\
    fn cacheFor(self, seconds: Int64) -> Route\n\
}\n\
impl Policy for Route {\n\
    fn cacheFor(self, seconds: Int64) -> Route { return self }\n\
}\n\
fn main() -> Int64 {\n\
    let r = Route { ok: true }\n\
    let out = r.cacheFor(60)\n\
    return 0\n\
}\n";

#[test]
fn hover_shows_a_protocol_methods_doc_comment() {
    let dir = std::env::temp_dir().join(format!("vyrn_lsp_protodoc_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("p.vyrn"), PROTOCOL_DOC_SRC).unwrap();
    let uri = file_uri(&dir.join("p.vyrn"));
    let mut client = spawn_client();
    did_open(&mut client, &uri, "vyrn", PROTOCOL_DOC_SRC);

    let (l, c) = pos_after(PROTOCOL_DOC_SRC, "fn cacheFor");
    let hover = hover_value(&mut client, &uri, l, c - 1).expect("hover on the signature");
    assert!(
        hover.contains("max-age=N"),
        "signature hover carries the doc: {hover}"
    );

    let (l, c) = pos_after(PROTOCOL_DOC_SRC, "r.cacheFor");
    let hover = hover_value(&mut client, &uri, l, c - 1).expect("hover on the call");
    assert!(
        hover.contains("max-age=N"),
        "call-site hover carries the doc: {hover}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

// A generated stub has no source file and no doc of its own; the symbol map a
// generator bakes in supplies both, and the derived route.

const RPC_WIRE: &str = "/// One note, as it crosses the wire.
export type Note = { text: String }
export type NoteReq = { id: Int64 }
";

const RPC_API: &str = "import { Note, NoteReq } from \"../../shared/wire\"

/// Fetch one note by id. The doc a generated stub has to borrow.
export fn byId(req: NoteReq) -> Note {
    return Note { text: req.id.toString() }
}
";

const RPC_BOOT: &str = "import { client } from \"std/web/rpc\"
import * as api from client(\"./server/api\")

fn onNote(r: api.RpcReply<api.Note>) {
}

fn main() -> Int64 {
    api.notesById(api.NoteReq { id: 1 }, onNote)
    return 0
}
";

/// Writes a wire module, one api procedure, and a client root that generates
/// stubs over the api directory.
fn rpc_scratch() -> std::path::PathBuf {
    let n = SCRATCH_COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("vyrn_lsp_m3_{}_{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("server/api")).unwrap();
    std::fs::create_dir_all(dir.join("shared")).unwrap();
    std::fs::write(
        dir.join("vyrn.von"),
        r#"import type { Project } from "std/project"
Project { client: "boot.vyrn" }
"#,
    )
    .unwrap();
    std::fs::write(dir.join("shared/wire.vyrn"), RPC_WIRE).unwrap();
    std::fs::write(dir.join("server/api/notes.vyrn"), RPC_API).unwrap();
    std::fs::write(dir.join("boot.vyrn"), RPC_BOOT).unwrap();
    dir
}

#[test]
fn a_generated_stub_borrows_its_declarations_doc_and_shows_its_derived_route() {
    let dir = rpc_scratch();
    let uri = file_uri(&dir.join("boot.vyrn"));
    let mut client = spawn_client();
    did_open(&mut client, &uri, "vyrn", RPC_BOOT);

    let (l, c) = pos_after(RPC_BOOT, "api.notesById");
    let hover = hover_value(&mut client, &uri, l, c - 1).expect("hover on the generated stub");
    assert!(hover.contains("fn notesById(req: NoteReq"), "{hover}");
    assert!(
        hover.contains("Fetch one note by id"),
        "the origin's doc is borrowed: {hover}"
    );
    assert!(
        hover.contains("`POST /_/notes/byId` · convention"),
        "{hover}"
    );
    assert!(hover.contains("generated from `byId` in"), "{hover}");
    assert!(hover.contains("server/api/notes.vyrn:4"), "{hover}");

    let _ = std::fs::remove_dir_all(&dir);
    let _ = client.child.kill();
}

#[test]
fn go_to_definition_on_a_generated_stub_lands_on_the_declaration() {
    let dir = rpc_scratch();
    let uri = file_uri(&dir.join("boot.vyrn"));
    let mut client = spawn_client();
    did_open(&mut client, &uri, "vyrn", RPC_BOOT);

    let (l, c) = pos_after(RPC_BOOT, "api.notesById");
    let id = serde_json::json!("m3def");
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "id": id, "method": "textDocument/definition",
        "params": { "textDocument": { "uri": uri }, "position": { "line": l, "character": c - 1 } }
    }));
    let resp = client.read_response(&id);
    let loc = resp
        .get("result")
        .cloned()
        .unwrap_or(serde_json::Value::Null);
    let target = loc
        .pointer("/uri")
        .and_then(|u| u.as_str())
        .unwrap_or_default();
    assert!(
        target.ends_with("server/api/notes.vyrn"),
        "lands on the api module: {loc}"
    );
    // `byId` is at 1-based line 4, column 11. Only the map knows the column;
    // the AST carries a line alone.
    assert_eq!(
        loc.pointer("/range/start/line").and_then(|l| l.as_i64()),
        Some(3),
        "{loc}"
    );
    assert_eq!(
        loc.pointer("/range/start/character")
            .and_then(|c| c.as_i64()),
        Some(10),
        "{loc}"
    );

    // A re-emitted type has lost its file in the generated source; only the map
    // says it came from `shared/wire.vyrn`.
    let (tl, tc) = pos_after(RPC_BOOT, "api.NoteReq {");
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "id": "m3ty", "method": "textDocument/definition",
        "params": { "textDocument": { "uri": uri }, "position": { "line": tl, "character": tc - 3 } }
    }));
    let resp = client.read_response(&serde_json::json!("m3ty"));
    let t = resp
        .pointer("/result/uri")
        .and_then(|u| u.as_str())
        .unwrap_or_default();
    assert!(
        t.ends_with("shared/wire.vyrn"),
        "a re-emitted type jumps home: {resp}"
    );

    let _ = std::fs::remove_dir_all(&dir);
    let _ = client.child.kill();
}

#[test]
fn a_procedure_declaration_hovers_with_the_route_it_is_mounted_at() {
    let dir = rpc_scratch();
    let api_uri = file_uri(&dir.join("server/api/notes.vyrn"));
    let mut client = spawn_client();
    // Only the api module is open and it reaches no generator, so the facts
    // come from the ranked probe over the roots that mount a surface.
    did_open(&mut client, &api_uri, "vyrn", RPC_API);

    let (l, c) = pos_after(RPC_API, "export fn byId");
    let hover = hover_value(&mut client, &api_uri, l, c - 1).expect("hover on the declaration");
    assert!(hover.contains("fn byId(req: NoteReq) -> Note"), "{hover}");
    assert!(hover.contains("Fetch one note by id"), "{hover}");
    assert!(
        hover.contains("`POST /_/notes/byId` · convention"),
        "the derived route: {hover}"
    );

    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "id": "m3lens", "method": "vyrn/routeLenses",
        "params": { "textDocument": { "uri": api_uri } }
    }));
    let resp = client.read_response(&serde_json::json!("m3lens"));
    let lenses = resp["result"].as_array().cloned().unwrap_or_default();
    assert_eq!(
        lenses.len(),
        1,
        "one lens per DECLARATION, not per generated symbol: {lenses:?}"
    );
    assert_eq!(lenses[0]["line"].as_i64(), Some(3), "{lenses:?}");
    assert_eq!(
        lenses[0]["title"].as_str(),
        Some("POST /_/notes/byId · convention")
    );

    let wire_uri = file_uri(&dir.join("shared/wire.vyrn"));
    did_open(&mut client, &wire_uri, "vyrn", RPC_WIRE);
    let (wl, wc) = pos_after(RPC_WIRE, "export type Note ");
    let h = hover_value(&mut client, &wire_uri, wl, wc - 6).unwrap_or_default();
    assert!(
        !h.contains("POST"),
        "a wire type is mounted at nothing: {h}"
    );

    let _ = std::fs::remove_dir_all(&dir);
    let _ = client.child.kill();
}

// Rename across the generated boundary: `byId` is `api.notesById` in
// the client, and only the symbol map relates the two. The edit spans sources
// only; a generated module is regenerated from the renamed declaration.

/// Renames at `(line, ch)`; returns `line:char=newText` edits per file URI, or
/// the error message.
fn rename_at(
    client: &mut LspClient,
    uri: &str,
    line: u32,
    ch: u32,
    new_name: &str,
) -> (Vec<(String, Vec<String>)>, Option<String>) {
    let id = serde_json::json!(format!("rn{line}_{ch}"));
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "id": id, "method": "textDocument/rename",
        "params": {
            "textDocument": { "uri": uri },
            "position": { "line": line, "character": ch },
            "newName": new_name
        }
    }));
    let resp = client.read_response(&id);
    if let Some(msg) = resp.pointer("/error/message").and_then(|m| m.as_str()) {
        return (Vec::new(), Some(msg.to_string()));
    }
    let mut out: Vec<(String, Vec<String>)> = Vec::new();
    if let Some(changes) = resp.pointer("/result/changes").and_then(|c| c.as_object()) {
        for (file, edits) in changes {
            let spans: Vec<String> = edits
                .as_array()
                .cloned()
                .unwrap_or_default()
                .iter()
                .map(|e| {
                    format!(
                        "{}:{}={}",
                        e.pointer("/range/start/line")
                            .and_then(|v| v.as_i64())
                            .unwrap_or(-1),
                        e.pointer("/range/start/character")
                            .and_then(|v| v.as_i64())
                            .unwrap_or(-1),
                        e.get("newText").and_then(|v| v.as_str()).unwrap_or("")
                    )
                })
                .collect();
            out.push((file.clone(), spans));
        }
    }
    out.sort();
    (out, None)
}

fn edits_for<'a>(changes: &'a [(String, Vec<String>)], suffix: &str) -> &'a [String] {
    changes
        .iter()
        .find(|(f, _)| f.ends_with(suffix))
        .map(|(_, e)| e.as_slice())
        .unwrap_or_else(|| panic!("no edits for {suffix} in {changes:#?}"))
}

#[test]
fn renaming_a_procedure_follows_the_symbol_map_into_the_generated_call_site() {
    let dir = rpc_scratch();
    let api_uri = file_uri(&dir.join("server/api/notes.vyrn"));
    let mut client = spawn_client();
    did_open(&mut client, &api_uri, "vyrn", RPC_API);

    let (l, c) = pos_after(RPC_API, "export fn byId");

    let id = serde_json::json!("m4prep");
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "id": id, "method": "textDocument/prepareRename",
        "params": { "textDocument": { "uri": api_uri }, "position": { "line": l, "character": c - 1 } }
    }));
    let prep = client.read_response(&id);
    assert_eq!(
        prep.pointer("/result/placeholder").and_then(|p| p.as_str()),
        Some("byId"),
        "{prep}"
    );
    assert_eq!(
        prep.pointer("/result/range/start/line")
            .and_then(|v| v.as_i64()),
        Some(3),
        "{prep}"
    );
    assert_eq!(
        prep.pointer("/result/range/start/character")
            .and_then(|v| v.as_i64()),
        Some(10),
        "{prep}"
    );

    let (changes, err) = rename_at(&mut client, &api_uri, l, c - 1, "fetch");
    assert!(err.is_none(), "{err:?}");

    assert_eq!(edits_for(&changes, "server/api/notes.vyrn"), ["3:10=fetch"]);
    // The call site takes the name the generator derives.
    assert_eq!(edits_for(&changes, "boot.vyrn"), ["7:8=notesFetch"]);
    assert_eq!(changes.len(), 2, "sources only: {changes:#?}");

    let _ = std::fs::remove_dir_all(&dir);
    let _ = client.child.kill();
}

#[test]
fn renaming_a_wire_type_follows_both_the_direct_import_and_the_re_emitted_copy() {
    let dir = rpc_scratch();
    let wire_uri = file_uri(&dir.join("shared/wire.vyrn"));
    let mut client = spawn_client();
    did_open(&mut client, &wire_uri, "vyrn", RPC_WIRE);

    let (l, c) = pos_after(RPC_WIRE, "export type Note");
    let (changes, err) = rename_at(&mut client, &wire_uri, l, c - 1, "Memo");
    assert!(err.is_none(), "{err:?}");

    assert_eq!(edits_for(&changes, "shared/wire.vyrn"), ["1:12=Memo"]);
    // The api module imports it directly; `NoteReq` is a different token.
    assert_eq!(
        edits_for(&changes, "server/api/notes.vyrn"),
        ["0:9=Memo", "3:32=Memo", "4:11=Memo"]
    );
    // The client never imports it: `client()` re-emits the declaration, and
    // only the map records where the copy came from.
    assert_eq!(edits_for(&changes, "boot.vyrn"), ["3:30=Memo"]);

    let _ = std::fs::remove_dir_all(&dir);
    let _ = client.child.kill();
}

#[test]
fn rename_refuses_what_it_cannot_carry_through_rather_than_doing_half_of_it() {
    let dir = rpc_scratch();
    let api_uri = file_uri(&dir.join("server/api/notes.vyrn"));
    let boot_uri = file_uri(&dir.join("boot.vyrn"));
    let mut client = spawn_client();
    did_open(&mut client, &api_uri, "vyrn", RPC_API);
    did_open(&mut client, &boot_uri, "vyrn", RPC_BOOT);

    // A non-identifier would break lexing in every file the rename touched.
    let (l, c) = pos_after(RPC_API, "export fn byId");
    let (_, err) = rename_at(&mut client, &api_uri, l, c - 1, "by Id");
    assert!(err.unwrap_or_default().contains("not a valid identifier"));

    // A local binding.
    let (bl, bc) = pos_after(RPC_API, "Note { text: req");
    let (_, err) = rename_at(&mut client, &api_uri, bl, bc - 1, "x");
    assert!(err.unwrap_or_default().contains("no declaration here"));

    // An imported name: renameable, but not from here.
    let (il, ic) = pos_after(RPC_API, "    return Note");
    let (_, err) = rename_at(&mut client, &api_uri, il, ic - 1, "x");
    assert!(err
        .unwrap_or_default()
        .contains("not declared in this file"));

    // A generated name: rename the declaration it stands for instead.
    let (gl, gc) = pos_after(RPC_BOOT, "api.notesById");
    let (_, err) = rename_at(&mut client, &boot_uri, gl, gc - 1, "x");
    assert!(
        err.is_some(),
        "a generated symbol is not renameable in place"
    );

    let _ = std::fs::remove_dir_all(&dir);
    let _ = client.child.kill();
}

/// In `examples/bin`, three generators in three roots map `create`: `client()`
/// as `pastesCreate`, `rpc()` as `rpcHandlePastesCreate`, `http()` as `create`.
/// Asserted by names and files, not line numbers, so editing the example does
/// not break the test.
#[test]
fn renaming_a_procedure_in_the_corpus_reaches_every_generated_call_site() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/bin");
    let api = root.join("server/api/pastes.vyrn");
    let text = std::fs::read_to_string(&api).expect("examples/bin/server/api/pastes.vyrn");
    let uri = file_uri(&api);
    let mut client = spawn_client();
    did_open(&mut client, &uri, "vyrn", &text);

    let (l, c) = pos_after(&text, "export mut fn create");
    let (changes, err) = rename_at(&mut client, &uri, l, c - 1, "add");
    assert!(err.is_none(), "{err:?}");

    let decl = format!("{l}:{}=add", c - "create".len() as u32);
    assert_eq!(edits_for(&changes, "server/api/pastes.vyrn"), [decl]);
    let draft: Vec<&str> = edits_for(&changes, "client/draft.vyrn")
        .iter()
        .map(|s| s.as_str())
        .collect();
    assert_eq!(draft.len(), 1, "{draft:?}");
    assert!(
        draft[0].ends_with("=pastesAdd"),
        "the derived stub name moves too: {draft:?}"
    );
    // `http()`'s re-export: the import list and `POST(create("/"))`.
    let http: Vec<&str> = edits_for(&changes, "pastes.http.vyrn")
        .iter()
        .map(|s| s.as_str())
        .collect();
    assert_eq!(http.len(), 2, "{http:?}");
    assert!(http.iter().all(|e| e.ends_with("=add")), "{http:?}");
    assert_eq!(changes.len(), 3, "{changes:#?}");

    let _ = client.child.kill();
}

/// A project root over the file cap still renames: only the files that name the
/// declaration are read as candidates, however many `.vyrn` files sit beside them.
#[test]
fn rename_in_a_root_with_hundreds_of_unrelated_files_reaches_its_importer() {
    let dir = std::env::temp_dir().join(format!("vyrn_lsp_bigroot_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("app")).unwrap();
    std::fs::create_dir_all(dir.join("corpus")).unwrap();
    std::fs::write(dir.join("vyrn.von"), EMPTY_PROJECT).unwrap();
    let decl = "export fn total() -> Int64 {
    return 1
}
";
    let user = "import { total } from \"./lib\"
fn main() {
    print(total())
}
import { print } from \"std/io\"\n";
    std::fs::write(dir.join("app/lib.vyrn"), decl).unwrap();
    std::fs::write(dir.join("app/user.vyrn"), user).unwrap();
    for i in 0..520 {
        std::fs::write(
            dir.join(format!("corpus/f{i}.vyrn")),
            "fn f() -> Int64 {
    return 2
}
",
        )
        .unwrap();
    }
    let uri = file_uri(&dir.join("app/lib.vyrn"));
    let mut client = spawn_client();
    did_open(&mut client, &uri, "vyrn", decl);

    let (l, c) = pos_after(decl, "export fn total");
    let (changes, err) = rename_at(&mut client, &uri, l, c - 1, "sum");
    assert!(err.is_none(), "{err:?}");
    assert_eq!(
        edits_for(&changes, "app/user.vyrn").len(),
        2,
        "{changes:#?}"
    );
    assert_eq!(changes.len(), 2, "{changes:#?}");

    let _ = client.child.kill();
    let _ = std::fs::remove_dir_all(&dir);
}

/// A page imports `recent` directly, in a `<script>` body whose lines are
/// offset from the file's.
#[test]
fn renaming_a_procedure_in_the_corpus_reaches_a_pages_script_body() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/bin");
    let api = root.join("server/api/pastes.vyrn");
    let text = std::fs::read_to_string(&api).expect("examples/bin/server/api/pastes.vyrn");
    let uri = file_uri(&api);
    let mut client = spawn_client();
    did_open(&mut client, &uri, "vyrn", &text);

    let (l, c) = pos_after(&text, "export fn recent");
    let (changes, err) = rename_at(&mut client, &uri, l, c - 1, "latest");
    assert!(err.is_none(), "{err:?}");

    let page: Vec<&str> = edits_for(&changes, "app/routes/index.vyx")
        .iter()
        .map(|s| s.as_str())
        .collect();
    // The import and the one call; `recentRows` and comment prose do not move.
    assert_eq!(page.len(), 2, "{page:?}");
    assert!(page.iter().all(|e| e.ends_with("=latest")), "{page:?}");
    // The import is on 1-based line 15 of the file.
    assert!(
        page[0].starts_with("14:"),
        "script-body lines map back to the file: {page:?}"
    );

    let _ = client.child.kill();
}

/// An `Iterate` impl whose `nth` projects an element, and a declared `Copy`.
const CONTAINER_SRC: &str = "type Ring = { data: Array<Int64> }

impl Iterate for Ring {
    fn size(self) -> Int64 {
        return self.data.length
    }
    fn nth(read self, i: Int64) -> read Int64 {
        return self.data[i]
    }
}

impl Copy for Ring {
    fn copy(self) -> Ring {
        return Ring { data: [] }
    }
}

fn main() -> Int64 {
    let r = Ring { data: [] }
    let q = r.copy()
    let mut t = 0
    for x in q {
        t = t + x
    }
    return t
}
";

#[test]
fn a_user_container_checks_and_hovers_in_the_editor() {
    let dir = std::env::temp_dir().join(format!("vyrn_lsp_container_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("c.vyrn"), CONTAINER_SRC).unwrap();
    let uri = file_uri(&dir.join("c.vyrn"));
    let mut client = spawn_client();
    did_open(&mut client, &uri, "vyrn", CONTAINER_SRC);

    let notif = client.read_notification("textDocument/publishDiagnostics");
    let diags = notif["params"]["diagnostics"].as_array().unwrap();
    assert!(diags.is_empty(), "expected no diagnostics, got {diags:?}");

    let (l, c) = pos_after(CONTAINER_SRC, "for x");
    let hover = hover_value(&mut client, &uri, l, c - 1).expect("hover on the loop variable");
    assert!(
        hover.contains("Int64"),
        "the loop variable hovers as its element type: {hover}"
    );

    let (l, c) = pos_after(CONTAINER_SRC, "let q");
    let hover = hover_value(&mut client, &uri, l, c - 1).expect("hover on the copy");
    assert!(
        hover.contains("Ring"),
        "a declared copy hovers as its type: {hover}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

/// Driven over the wire for the wire shapes: the modifier bit must match the
/// advertised legend, and an inlay hint must arrive at a 0-based position.
#[test]
fn the_memory_model_reaches_hover_tokens_and_inlay_hints() {
    let mut client = LspClient::spawn().expect("spawn vyrn-lsp");
    let init_id = serde_json::json!(1);
    client.send(&serde_json::json!({
        "jsonrpc": "2.0",
        "id": init_id,
        "method": "initialize",
        "params": { "capabilities": {}, "processId": null }
    }));
    let init = client.read_response(&init_id);
    let caps = init.pointer("/result/capabilities").expect("capabilities");
    assert!(
        caps.get("inlayHintProvider").is_some(),
        "inlay hints advertised: {caps}"
    );
    let mods = caps
        .pointer("/semanticTokensProvider/legend/tokenModifiers")
        .and_then(|m| m.as_array())
        .expect("the token legend");
    assert_eq!(mods[3].as_str(), Some("modification"), "legend: {mods:?}");
    client.send(&serde_json::json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }));

    let uri = "file:///memory/model.vyrn";
    let src = "\
fn take(s: consume String) -> Int64 { return 1 }
fn main() -> Int64 {
    let a = \"x\" + \"y\"
    let n = take(a)
    let b = \"p\" + \"q\"
    print(b)
    return n
}
import { print } from \"std/io\"\n";
    client.send(&serde_json::json!({
        "jsonrpc": "2.0",
        "method": "textDocument/didOpen",
        "params": {
            "textDocument": { "uri": uri, "languageId": "vyrn", "version": 1, "text": src }
        }
    }));
    let notif = client.read_notification("textDocument/publishDiagnostics");
    let diags = notif
        .pointer("/params/diagnostics")
        .and_then(|d| d.as_array())
        .unwrap();
    assert!(diags.is_empty(), "clean source: {diags:?}");

    let mut ids = Ids::new();

    // `a` in `let a = ..`.
    let id = ids.next();
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "id": id, "method": "textDocument/hover",
        "params": { "textDocument": { "uri": uri }, "position": { "line": 2, "character": 8 } }
    }));
    let hover = client.read_response(&id);
    let text = hover
        .pointer("/result/contents/value")
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_string();
    assert!(
        text.contains("memory: moved at line 4 into `take(..)`"),
        "hover: {text}"
    );

    // `b` lives to block exit.
    let id = ids.next();
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "id": id, "method": "textDocument/hover",
        "params": { "textDocument": { "uri": uri }, "position": { "line": 4, "character": 8 } }
    }));
    let hover = client.read_response(&id);
    let text = hover
        .pointer("/result/contents/value")
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_string();
    assert!(
        text.contains("memory: reclaimed at block exit"),
        "hover: {text}"
    );

    let id = ids.next();
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "id": id, "method": "textDocument/inlayHint",
        "params": {
            "textDocument": { "uri": uri },
            "range": {
                "start": { "line": 0, "character": 0 },
                "end": { "line": 20, "character": 0 }
            }
        }
    }));
    let hints = client.read_response(&id);
    let list = hints
        .get("result")
        .and_then(|r| r.as_array())
        .expect("hints: {hints}");
    // Type hints share the request; a move hint's label starts with `moved into`.
    let moves: Vec<&serde_json::Value> = list
        .iter()
        .filter(|h| {
            h["label"]
                .as_str()
                .is_some_and(|l| l.starts_with("moved into"))
        })
        .collect();
    assert_eq!(moves.len(), 1, "one move, one hint: {list:?}");
    assert_eq!(
        moves[0].pointer("/position/line").unwrap().as_i64(),
        Some(3)
    );
    assert_eq!(
        moves[0].get("label").unwrap().as_str(),
        Some("moved into take(..)")
    );

    // The last use carries the `modification` modifier, bit 3. Tokens are
    // delta-encoded `[dline, dstart, len, type, mods]`.
    let id = ids.next();
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "id": id, "method": "textDocument/semanticTokens/full",
        "params": { "textDocument": { "uri": uri } }
    }));
    let toks = client.read_response(&id);
    let data: Vec<i64> = toks
        .pointer("/result/data")
        .and_then(|d| d.as_array())
        .expect("token data")
        .iter()
        .map(|v| v.as_i64().unwrap())
        .collect();
    let mut line = 0i64;
    let mut marked = Vec::new();
    for q in data.chunks(5) {
        line += q[0];
        if q[4] & (1 << 3) != 0 {
            marked.push(line);
        }
    }
    // Only the `a` handed to `take`: a declaration is never a last use, and
    // `b` has none.
    assert_eq!(marked, vec![3], "marked last uses: {marked:?}");
}

/// The method-form call resolves to the container's impl function, not the `Map`
/// builtin, while a `Map` receiver elsewhere keeps the builtin.
#[test]
fn a_containers_own_remove_takes_the_method_form() {
    let dir = std::env::temp_dir().join(format!("vyrn-lsp-shadow-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("bag.vyrn"),
        "export type Bag = { export items: Array<Int64> }\n\
         impl Bag {\n\
         fn add(modify self, v: Int64) -> Int64 { self.items.push(v)\n return self.items.length }\n\
         fn remove(modify self, i: Int64) -> Bool { let x = self.items.swapRemove(i)\n return true }\n\
         }\n",
    )
    .unwrap();
    let app = "\
import { Bag } from \"./bag\"
fn main() -> Int64 {
    let mut b = Bag { items: [] }
    let n = b.add(7)
    let gone = b.remove(0)
    return n
}
";
    let app_path = dir.join("app.vyrn");
    std::fs::write(&app_path, app).unwrap();
    let uri = file_uri(&app_path);

    let mut client = spawn_client();
    did_open(&mut client, &uri, "vyrn", app);
    let notif = client.read_notification("textDocument/publishDiagnostics");
    let diags = notif["params"]["diagnostics"].as_array().unwrap();
    assert!(
        diags.is_empty(),
        "method-form `remove` on a container: {diags:?}"
    );

    let (l, c) = at(app, 5, "b.remove");
    let target = definition_target(&mut client, &uri, l, c + 2).expect("definition on b.remove");
    assert!(
        target.ends_with("/bag.vyrn"),
        "b.remove → bag.vyrn: {target}"
    );

    // A `Map` receiver keeps the builtin.
    let maps = "\
fn main() -> Int64 {
    let mut m: Map<String, Int64> = [:]
    let had = m.remove(\"k\")
    return m.length
}
";
    let maps_path = dir.join("maps.vyrn");
    std::fs::write(&maps_path, maps).unwrap();
    let maps_uri = file_uri(&maps_path);
    did_open(&mut client, &maps_uri, "vyrn", maps);
    let notif = client.read_notification("textDocument/publishDiagnostics");
    let diags = notif["params"]["diagnostics"].as_array().unwrap();
    assert!(diags.is_empty(), "builtin `remove` on a Map: {diags:?}");
    let (l, c) = at(maps, 3, "m.remove");
    let labels = completion_labels(&mut client, &maps_uri, l, c + 2);
    assert!(
        labels.contains(&"remove".to_string()),
        "map completes `remove`: {labels:?}"
    );

    let _ = client.child.kill();
    let _ = std::fs::remove_dir_all(&dir);
}

/// Every inlay hint for the whole document, as `(line, character, label)`.
fn inlay_hints(client: &mut LspClient, uri: &str) -> Vec<(u32, u32, String)> {
    let id = serde_json::json!(format!("inlay-{uri}"));
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "id": id, "method": "textDocument/inlayHint",
        "params": {
            "textDocument": { "uri": uri },
            "range": {
                "start": { "line": 0, "character": 0 },
                "end": { "line": 100000, "character": 0 }
            }
        }
    }));
    let resp = client.read_response(&id);
    resp.get("result")
        .and_then(|r| r.as_array())
        .expect("an inlay hint list")
        .iter()
        .map(|h| {
            (
                h.pointer("/position/line").unwrap().as_u64().unwrap() as u32,
                h.pointer("/position/character").unwrap().as_u64().unwrap() as u32,
                label_text(&h["label"]),
            )
        })
        .collect()
}

/// A hint's label as one string: a plain label, or its parts' values joined.
fn label_text(label: &serde_json::Value) -> String {
    match label.as_array() {
        Some(parts) => parts.iter().map(|p| p["value"].as_str().unwrap()).collect(),
        None => label.as_str().unwrap().to_string(),
    }
}

/// The type hints only; a type hint's label starts with `: `.
fn type_hints(client: &mut LspClient, uri: &str) -> Vec<(u32, u32, String)> {
    inlay_hints(client, uri)
        .into_iter()
        .filter(|(_, _, l)| l.starts_with(": "))
        .collect()
}

/// Over `examples/copy.vyrn`: `let p = o.copy()` hides `p`'s type, while the
/// record literal above names `Outer`.
#[test]
fn a_binding_gets_a_type_hint_when_its_line_hides_the_type() {
    let path = std::path::Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../examples/copy.vyrn"
    ));
    let src = std::fs::read_to_string(path).expect("examples/copy.vyrn should exist");
    let uri = file_uri(path);
    let mut client = spawn_client();
    did_open(&mut client, &uri, "vyrn", &src);
    let diags = read_diags_for(&mut client, "copy.vyrn");
    let list = diags["params"]["diagnostics"].as_array().unwrap();
    assert!(list.is_empty(), "the example is clean: {list:?}");

    let hints = type_hints(&mut client, &uri);

    let (pline, pcol) = pos_after(&src, "    let p");
    let shown: Vec<&(u32, u32, String)> = hints.iter().filter(|(l, _, _)| *l == pline).collect();
    assert_eq!(
        shown.len(),
        1,
        "one hint on the copy line, at {pline}: {shown:?}"
    );
    assert_eq!(shown[0].2, ": Outer", "the copy takes the receiver's type");
    assert_eq!(shown[0].1, pcol, "the hint sits after the name `p`");

    let (oline, _) = pos_after(&src, "    let mut o = Outer {");
    let on_o: Vec<&(u32, u32, String)> = hints.iter().filter(|(l, _, _)| *l == oline).collect();
    assert!(on_o.is_empty(), "a record literal names its type: {on_o:?}");

    let _ = client.child.kill();
}

/// A declared type in a type hint is its own label part, located at its declaration; a
/// built-in type around it stays plain.
#[test]
fn a_type_hint_names_its_declared_types_with_their_locations() {
    let src = "type Json = { s: String }

fn make() -> Array<Json> {
    [Json { s: \"a\" }]
}

fn main() {
    let xs = make()
    print(xs.length.toString())
}
import { print } from \"std/io\"\n";
    let uri = "file:///typeparts.vyrn";
    let mut client = spawn_client();
    did_open(&mut client, uri, "vyrn", src);
    let _ = read_diags_for(&mut client, "typeparts.vyrn");
    let id = serde_json::json!("typeparts");
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "id": id, "method": "textDocument/inlayHint",
        "params": {
            "textDocument": { "uri": uri },
            "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 99, "character": 0 } }
        }
    }));
    let resp = client.read_response(&id);
    let hint = (resp["result"].as_array().expect("hints").iter())
        .find(|h| h["position"]["line"] == 7 && label_text(&h["label"]).starts_with(": "))
        .expect("the type hint on `xs`")
        .clone();
    let parts: Vec<(String, Option<u64>)> = (hint["label"].as_array().expect("label parts").iter())
        .map(|p| {
            let at = p
                .pointer("/location/range/start/line")
                .and_then(|l| l.as_u64());
            (p["value"].as_str().unwrap().to_string(), at)
        })
        .collect();
    let want: Vec<(String, Option<u64>)> = vec![
        (": Array<".into(), None),
        ("Json".into(), Some(0)),
        (">".into(), None),
    ];
    assert_eq!(parts, want, "{hint}");
    assert_eq!(hint["label"][1]["location"]["uri"], uri);
    assert_eq!(
        hint["label"][1]["location"]["range"]["start"]["character"],
        5
    );
    let _ = client.child.kill();
}

/// Both read the same row of the cached analysis.
#[test]
fn a_type_hint_agrees_with_the_hover_at_the_same_binding() {
    let path = std::path::Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../examples/copy.vyrn"
    ));
    let src = std::fs::read_to_string(path).expect("examples/copy.vyrn should exist");
    let uri = file_uri(path);
    let mut client = spawn_client();
    did_open(&mut client, &uri, "vyrn", &src);
    let _ = read_diags_for(&mut client, "copy.vyrn");

    let hints = type_hints(&mut client, &uri);
    assert!(hints.len() > 8, "the file binds plenty: {}", hints.len());
    for (line, ch, label) in &hints {
        // The hint is drawn just past the name; hover wants a column inside it.
        let hover = hover_value(&mut client, &uri, *line, ch - 1)
            .unwrap_or_else(|| panic!("hover at the binding on line {line}"));
        let sig = hover
            .lines()
            .find(|l| l.starts_with("let ") || l.starts_with("for "))
            .unwrap_or_else(|| panic!("a binding signature in: {hover}"));
        let ty = sig
            .split_once(": ")
            .unwrap_or_else(|| panic!("a type in the signature: {sig}"))
            .1;
        assert_eq!(
            format!(": {ty}"),
            *label,
            "hint and hover disagree on line {line}"
        );
    }
    let _ = client.child.kill();
}

/// An annotation, a record literal and a literal value name the type on the
/// line; only the call earns a hint.
#[test]
fn a_line_that_already_names_the_type_gets_no_hint() {
    let dir = std::env::temp_dir().join(format!("vyrn-lsp-inlay-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let src = "\
type Point = { x: Int64, y: Int64 }
fn made() -> Point { return Point { x: 1, y: 2 } }
fn main() -> Int64 {
    let annotated: Int64 = 7
    let record = Point { x: 3, y: 4 }
    let number = 41
    let text = \"hello\"
    let flag = true
    let list = [1, 2, 3]
    let called = made()
    print(text)
    if flag { print(\"y\") }
    return annotated + record.x + number + list[0] + called.y
}
import { print } from \"std/io\"\n";
    let path = dir.join("hints.vyrn");
    std::fs::write(&path, src).unwrap();
    let uri = file_uri(&path);
    let mut client = spawn_client();
    did_open(&mut client, &uri, "vyrn", src);
    let diags = read_diags_for(&mut client, "hints.vyrn");
    let list = diags["params"]["diagnostics"].as_array().unwrap();
    assert!(list.is_empty(), "the fixture is clean: {list:?}");

    let hints = type_hints(&mut client, &uri);
    let labels: Vec<&str> = hints.iter().map(|(_, _, l)| l.as_str()).collect();
    assert_eq!(
        labels,
        vec![": Point"],
        "only the call hides its type: {hints:?}"
    );
    let (cline, _) = pos_after(src, "    let called");
    assert_eq!(hints[0].0, cline, "the hint is on the call line");

    let _ = client.child.kill();
    let _ = std::fs::remove_dir_all(&dir);
}

/// The `<script>` binds by a call, an annotation and a literal; only the call
/// hides its type.
const VYX_HINTS: &str = "<script>\n\
    type Row = { title: String }\n\
    props { item: Row, words: Array<String> }\n\
    fn made() -> Row {\n\
    return Row { title: \"t\" }\n\
    }\n\
    fn label(r: Row) -> String {\n\
    let built = made()\n\
    let named: String = \"x\"\n\
    let plain = \"y\"\n\
    return built.title + named + plain + r.title\n\
    }\n\
    </script>\n\
    <template>\n\
    <ul>\n\
    <li>{{ label(item) }}</li>\n\
    <li v-for=\"w in words\" :key=\"w\">{{ w }}</li>\n\
    </ul>\n\
    </template>\n";

/// The script line is copied verbatim into the synthesized module, so the hint
/// maps back column-exactly.
#[test]
fn a_vyx_script_binding_gets_a_type_hint_at_its_own_position() {
    let dir = vyx_scratch("inlay", VYX_HINTS);
    let mut client = spawn_client();
    let app_uri = file_uri(&dir.join("app.vyrn"));
    let vyx_uri = file_uri(&dir.join("comp/Widget.vyx"));
    did_open(&mut client, &app_uri, "vyrn", VYX_APP);
    let _ = read_diags_for(&mut client, "Widget.vyx");
    did_open(&mut client, &vyx_uri, "vyx", VYX_HINTS);

    let hints = type_hints(&mut client, &vyx_uri);
    assert_eq!(
        hints.len(),
        1,
        "only the call hides its type in the script: {hints:?}"
    );
    let (bline, bcol) = pos_after(VYX_HINTS, "let built");
    assert_eq!(hints[0].0, bline, "the hint is on the `built` line");
    assert_eq!(hints[0].1, bcol, "the hint sits just past the name");
    assert_eq!(hints[0].2, ": Row", "the call returns the prop's type");

    // Template lines hold no binding of the author's. The generated module
    // binds on the `v-for` line under an invented name, which must not show.
    let (tline, _) = pos_after(VYX_HINTS, "<li>{{ label(item) }}");
    let (fline, _) = pos_after(VYX_HINTS, "<li v-for=\"w in words\"");
    assert!(
        !hints.iter().any(|(l, _, _)| *l == tline || *l == fline),
        "no hint in the template: {hints:?}"
    );

    let _ = client.child.kill();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_vyx_type_hint_agrees_with_the_hover_at_the_same_binding() {
    let dir = vyx_scratch("inlayhover", VYX_HINTS);
    let mut client = spawn_client();
    let app_uri = file_uri(&dir.join("app.vyrn"));
    let vyx_uri = file_uri(&dir.join("comp/Widget.vyx"));
    did_open(&mut client, &app_uri, "vyrn", VYX_APP);
    let _ = read_diags_for(&mut client, "Widget.vyx");
    did_open(&mut client, &vyx_uri, "vyx", VYX_HINTS);

    let hints = type_hints(&mut client, &vyx_uri);
    assert!(!hints.is_empty(), "the script binds something");
    for (line, ch, label) in &hints {
        let hover = hover_value(&mut client, &vyx_uri, *line, ch - 1)
            .unwrap_or_else(|| panic!("hover at the binding on line {line}"));
        let sig = hover
            .lines()
            .find(|l| l.starts_with("let ") || l.starts_with("for "))
            .unwrap_or_else(|| panic!("a binding signature in: {hover}"));
        let ty = sig
            .split_once(": ")
            .unwrap_or_else(|| panic!("a type in the signature: {sig}"))
            .1;
        assert_eq!(
            format!(": {ty}"),
            *label,
            "hint and hover disagree on line {line}"
        );
    }

    let _ = client.child.kill();
    let _ = std::fs::remove_dir_all(&dir);
}

/// The editor reads a pinned module through the build's reader, so it refuses
/// a tampered vendored blob and a specifier pinned twice.
#[test]
fn a_pin_the_build_refuses_is_refused_in_the_editor() {
    let root = std::env::temp_dir().join(format!("vyrn-lsp-pin-{}", std::process::id()));
    let spec = "https://x.invalid/dep.vyrn";
    let good = "export fn dep() -> Int64 { return 1 }\n";
    let sha = vyrn_frontend::hash::sha256_hex(good.as_bytes());
    let app = format!("import {{ dep }} from \"{spec}\"\nfn main() -> Int64 {{ return dep() }}\n");

    // The blob under the pinned name holds other bytes.
    let dir = root.join("tampered");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("vyrn_vendor/sha256")).unwrap();
    std::fs::write(dir.join("vyrn.von"), EMPTY_PROJECT).unwrap();
    std::fs::write(dir.join("vyrn.lock"), format!("{spec}\t{spec}\t{sha}\n")).unwrap();
    std::fs::write(
        dir.join("vyrn_vendor/sha256").join(&sha),
        "export fn dep() -> Int64 { return 99 }\n",
    )
    .unwrap();
    let app_path = dir.join("app.vyrn");
    std::fs::write(&app_path, &app).unwrap();

    let mut client = spawn_client();
    did_open(&mut client, &file_uri(&app_path), "vyrn", &app);
    let text = read_diags_for(&mut client, "app.vyrn").to_string();
    assert!(
        text.contains("does not match its recorded sha256"),
        "a tampered vendored blob must be refused, not analyzed: {text}"
    );
    let _ = client.child.kill();

    // One specifier, two pins: what a merge that appends produces.
    let dir = root.join("dupe");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("vyrn_vendor/sha256")).unwrap();
    std::fs::write(dir.join("vyrn.von"), EMPTY_PROJECT).unwrap();
    std::fs::write(
        dir.join("vyrn.lock"),
        format!("{spec}\t{spec}\t{sha}\n{spec}\t{spec}\tdeadbeef\n"),
    )
    .unwrap();
    std::fs::write(dir.join("vyrn_vendor/sha256").join(&sha), good).unwrap();
    let app_path = dir.join("app.vyrn");
    std::fs::write(&app_path, &app).unwrap();

    let mut client = spawn_client();
    did_open(&mut client, &file_uri(&app_path), "vyrn", &app);
    let text = read_diags_for(&mut client, "app.vyrn").to_string();
    assert!(
        text.contains("pinned twice"),
        "a lock the build refuses must not analyze clean: {text}"
    );
    let _ = client.child.kill();
}

/// A rule the kernel (`vyrn-lower`) states alone reaches the editor in the
/// words `vyrn check` uses; a sentence in other words is a second rule. The
/// witness is row 12 of the refusals census.
#[test]
fn a_rule_that_left_the_checker_is_still_shown_in_the_editor() {
    let path = std::path::Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../vyrn-cli/tests/unlicensed/u12_module_state_to_a_consume_parameter_heapless.vyrn"
    ));
    let src = std::fs::read_to_string(path).expect("row 12's program should exist");

    let mut client = spawn_client();
    did_open(&mut client, &file_uri(&path), "vyrn", &src);
    let diags = read_diags_for(&mut client, "u12_module_state");
    let list = diags["params"]["diagnostics"].as_array().unwrap();
    let said: Vec<&str> = list.iter().filter_map(|d| d["message"].as_str()).collect();
    assert_eq!(
        said,
        vec![
            "module state `g` may not be passed to a `consume` parameter via `take(..)`: \
             nothing may take ownership of module state (it lives for the whole module \
             and is never dropped)"
        ],
        "the editor says what `vyrn check` says"
    );
    assert_eq!(list[0]["range"]["start"]["line"].as_u64(), Some(10));
    let _ = client.child.kill();
}

/// Writes `files` under a new scratch directory and returns it.
fn scratch_project(tag: &str, files: &[(&str, &str)]) -> std::path::PathBuf {
    let n = SCRATCH_COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("vyrn_lsp_{tag}_{}_{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for (path, text) in files {
        let path = dir.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    dir
}

/// Returns each diagnostic of a publishDiagnostics note as its 0-based line
/// and the first line of its message, the sentence `vyrn check` prints.
fn said(notif: &serde_json::Value) -> Vec<(u64, String)> {
    notif["params"]["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| {
            let line = d["range"]["start"]["line"].as_u64().unwrap();
            let message = d["message"].as_str().unwrap();
            (line, message.lines().next().unwrap().to_string())
        })
        .collect()
}

/// Writes `files` under a scratch directory, opens `root` in a new server, and
/// returns what it publishes for `root` ([`said`]).
fn project_diagnostics(tag: &str, files: &[(&str, &str)], root: &str) -> Vec<(u64, String)> {
    let dir = scratch_project(tag, files);
    let root_path = dir.join(root);
    let text = std::fs::read_to_string(&root_path).unwrap();
    let mut client = spawn_client();
    did_open(&mut client, &file_uri(&root_path), "vyrn", &text);
    let notif = read_diags_for(&mut client, root.rsplit('/').next().unwrap());
    let _ = client.child.kill();
    let _ = std::fs::remove_dir_all(&dir);
    said(&notif)
}

/// An annotation generator `bad` whose function returns `ret`, declared
/// `-> String`.
fn bad_gen(ret: &str) -> String {
    format!(
        "export gen fn bad(t: TypeCode, iface: ModuleInterface) -> Code {{\n    \
         return vyrn\"fn \\{{name(\"bad\" + t.info.name)}}(v: \\{{name(t.info.name)}}) -> String {{\n    \
         return {ret}\n}}\n\"\n}}\n"
    )
}

const BAD_MAIN: &str = "import { bad } from \"./gen\"\n\n@bad\ntype P = { x: Int64 }\n\n\
                        fn main() -> Int64 {\n    print(badP(P { x: 1 }))\n    \
                        return 0\n}\nimport { print } from \"std/io\"\n";

/// A function an annotation writes is checked as `vyrn check` checks it.
#[test]
fn the_editor_checks_what_an_annotation_writes() {
    let said = project_diagnostics(
        "annotation",
        &[("gen.vyrn", &bad_gen("1")), ("main.vyrn", BAD_MAIN)],
        "main.vyrn",
    );
    let [(0, message)] = &said[..] else {
        panic!("one diagnostic at line 0: {said:?}")
    };
    assert!(
        message.starts_with("in generated by @bad() on P at ")
            && message.ends_with("/main.vyrn: return type mismatch: expected String, found Int64"),
        "{message}"
    );
}

/// The server keeps what an annotation wrote for the next edit. After the
/// generator's file changes on disk, an edit of the root shows what a new
/// server shows, so the kept output was not served for the changed program.
#[test]
fn an_edit_after_the_generator_changes_generates_again() {
    let dir = scratch_project(
        "regenerate",
        &[("gen.vyrn", &bad_gen("1")), ("main.vyrn", BAD_MAIN)],
    );
    let uri = file_uri(&dir.join("main.vyrn"));
    let edited = format!("{BAD_MAIN}// edit\n");
    let mut client = spawn_client();
    did_open(&mut client, &uri, "vyrn", BAD_MAIN);
    let before = said(&read_diags_for(&mut client, "main.vyrn"));
    assert_eq!(
        before.len(),
        1,
        "the first generator is refused: {before:?}"
    );
    std::fs::write(dir.join("gen.vyrn"), bad_gen("\\\"v\\\"")).unwrap();
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "method": "textDocument/didChange",
        "params": {
            "textDocument": { "uri": uri, "version": 2 },
            "contentChanges": [{ "text": edited }]
        }
    }));
    let after = said(&read_diags_for(&mut client, "main.vyrn"));
    let _ = client.child.kill();
    let mut fresh = spawn_client();
    did_open(&mut fresh, &uri, "vyrn", &edited);
    let expected = said(&read_diags_for(&mut fresh, "main.vyrn"));
    let _ = fresh.child.kill();
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(after, expected);
    assert!(
        expected.is_empty(),
        "the second generator is accepted: {expected:?}"
    );
}

/// Beside a type error, the typed judgment still refuses the bodies the error
/// does not reach, as `vyrn check` does.
#[test]
fn the_editor_shows_a_typed_refusal_beside_a_type_error() {
    let main = "fn f() -> Int64 {\n    let x = 1\n    x = 2\n    return x\n}\n\n\
                fn main() -> Int64 {\n    return nope()\n}\n";
    let said = project_diagnostics("typed", &[("main.vyrn", main)], "main.vyrn");
    assert_eq!(
        said,
        vec![
            (
                2,
                "cannot assign to `x` (declared without `mut`)".to_string()
            ),
            (7, "call to unknown function `nope`".to_string()),
        ]
    );
}

/// The floor decision the load leaves to the effect judgment is made, so a
/// browser artifact that reads the command line is refused.
#[test]
fn the_editor_makes_the_floor_decision() {
    let manifest = r#"import type { Project } from "std/project"
Project { artifacts: ["app": Artifact { entry: "client/boot.vyrn", target: "browser" }] }
"#;
    let boot = "fn main() -> Int64 {\n    let a = args()\n    print(a[0])\n    return 0\n}\nimport { args } from \"std/env\"\nimport { print } from \"std/io\"\n";
    let said = project_diagnostics(
        "floor",
        &[("vyrn.von", manifest), ("client/boot.vyrn", boot)],
        "client/boot.vyrn",
    );
    assert_eq!(
        said,
        vec![(
            1,
            "artifact `app` (browser) cannot include `client/boot.vyrn`: it reads the \
             command line"
                .to_string()
        )]
    );
}

/// The loader renames a type two modules declare (`Cfg` becomes `Cfg__from0`).
/// Hover, type hints and completion details name it as its module wrote it.
#[test]
fn hover_and_hints_name_a_renamed_type_as_its_module_wrote_it() {
    let n = SCRATCH_COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("vyrn_lsp_names_{}_{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("cfg.vyrn"),
        "export type Cfg = { export m: String }\n\
         export type Wrap = { export inner: Cfg }\n\
         export fn make() -> Cfg { return Cfg { m: \"a\" } }\n\
         export fn read(c: Cfg) -> Int64 { return 1 }\n\
         export fn wrap() -> Wrap { return Wrap { inner: make() } }\n",
    )
    .unwrap();
    let root = "import { make, read, wrap, Wrap } from \"./cfg.vyrn\"\n\
                type Cfg = { n: Int64 }\n\
                fn main() -> Int64 {\n    let c = make()\n    let d = read(c)\n    let mine = Cfg { n: 1 }\n    let w = wrap()\n    let z = w.inner\n    print(d)\n    return mine.n\n}\nimport { print } from \"std/io\"\n";
    let path = dir.join("main.vyrn");
    std::fs::write(&path, root).unwrap();
    let uri = file_uri(&path);
    let mut client = spawn_client();
    did_open(&mut client, &uri, "vyrn", root);
    let notif = client.read_notification("textDocument/publishDiagnostics");
    let diags = notif["params"]["diagnostics"].as_array().unwrap();
    assert!(diags.is_empty(), "{notif}");

    let make = hover_value(&mut client, &uri, 3, 13).expect("hover on make");
    let read = hover_value(&mut client, &uri, 4, 13).expect("hover on read");
    let c = hover_value(&mut client, &uri, 3, 8).expect("hover on c");
    let wrap = hover_value(&mut client, &uri, 0, 28).expect("hover on the imported type");
    let field = hover_value(&mut client, &uri, 7, 16).expect("hover on the field");
    let hints: Vec<String> = type_hints(&mut client, &uri)
        .into_iter()
        .map(|(_, _, l)| l)
        .collect();
    let details = completion_details(&mut client, &uri, 7, 14);
    let shown = hints.iter().chain([&make, &read, &c, &wrap, &field]);
    for text in shown.chain(details.iter().map(|(_, d)| d)) {
        assert!(!text.contains("__from"), "a linked name shows: {text}");
    }
    assert!(make.contains("fn make() -> Cfg"), "hover: {make}");
    assert!(read.contains("fn read(c: Cfg) -> Int64"), "hover: {read}");
    assert!(c.contains("let c: Cfg"), "hover: {c}");
    assert!(wrap.contains("type Wrap = { inner: Cfg }"), "hover: {wrap}");
    assert!(field.contains("inner: Cfg"), "hover: {field}");
    assert_eq!(
        hints.iter().filter(|h| *h == ": Cfg").count(),
        2,
        "{hints:?}"
    );
    assert!(
        details.contains(&("inner".to_string(), "inner: Cfg".to_string())),
        "completion: {details:?}"
    );

    let _ = client.child.kill();
    let _ = std::fs::remove_dir_all(&dir);
}

/// The loader gives every declaration and variant of a runtime module a reserved
/// spelling (`json$Json`, `json$JNull`). Hover and hints name them as `std/json`
/// wrote them.
#[test]
fn hover_and_hints_name_a_runtime_module_type_as_its_module_wrote_it() {
    let n = SCRATCH_COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("vyrn_lsp_rt_{}_{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let root = "import { Json, JNull } from \"std/json\"\n\
                fn main() -> Int64 {\n    let j: Json = JNull\n    let k = j\n    return 0\n}\n";
    let path = dir.join("main.vyrn");
    std::fs::write(&path, root).unwrap();
    let uri = file_uri(&path);
    let mut client = spawn_client();
    did_open(&mut client, &uri, "vyrn", root);
    let notif = client.read_notification("textDocument/publishDiagnostics");
    let diags = notif["params"]["diagnostics"].as_array().unwrap();
    assert!(diags.is_empty(), "{notif}");

    let k = hover_value(&mut client, &uri, 3, 8).expect("hover on k");
    let hints: Vec<String> = type_hints(&mut client, &uri)
        .into_iter()
        .map(|(_, _, l)| l)
        .collect();
    for text in hints.iter().chain([&k]) {
        assert!(!text.contains('$'), "a reserved name shows: {text}");
    }
    assert!(k.contains("let k: Json"), "hover: {k}");
    assert_eq!(hints, [": Json"], "{hints:?}");

    let _ = client.child.kill();
    let _ = std::fs::remove_dir_all(&dir);
}

/// `(label, detail)` of every completion item at the position.
fn completion_details(
    client: &mut LspClient,
    uri: &str,
    line: u32,
    ch: u32,
) -> Vec<(String, String)> {
    let id = serde_json::json!(format!("cd{line}_{ch}"));
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "id": id, "method": "textDocument/completion",
        "params": { "textDocument": { "uri": uri }, "position": { "line": line, "character": ch } }
    }));
    let resp = client.read_response(&id);
    let items = resp["result"].as_array().cloned().unwrap_or_default();
    items
        .iter()
        .map(|i| {
            let s = |k: &str| i[k].as_str().unwrap_or_default().to_string();
            (s("label"), s("detail"))
        })
        .collect()
}

/// A hover that shows two declarations of one spelling names each with the
/// module it comes from, as a refusal does.
#[test]
fn hover_tells_two_types_of_one_spelling_apart() {
    let n = SCRATCH_COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("vyrn_lsp_pair_{}_{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("b.vyrn"), "export type Cfg = { m: String }\n").unwrap();
    std::fs::write(
        dir.join("lib.vyrn"),
        "import { Cfg as Remote } from \"./b.vyrn\"\n\
         export type Cfg = { n: Int64 }\n\
         export fn pair(a: Cfg, b: Remote) -> Int64 { return a.n }\n",
    )
    .unwrap();
    let root = "import { pair } from \"./lib.vyrn\"\nfn main() -> Int64 { return 0 }\n";
    let path = dir.join("main.vyrn");
    std::fs::write(&path, root).unwrap();
    let uri = file_uri(&path);
    let mut client = spawn_client();
    did_open(&mut client, &uri, "vyrn", root);
    let notif = client.read_notification("textDocument/publishDiagnostics");
    let diags = notif["params"]["diagnostics"].as_array().unwrap();
    assert!(diags.is_empty(), "{notif}");

    let pair = hover_value(&mut client, &uri, 0, 10).expect("hover on pair");
    assert!(!pair.contains("__from"), "a linked name shows: {pair}");
    assert!(
        pair.contains("fn pair(a: Cfg from \"./lib.vyrn\", b: Cfg from \""),
        "hover: {pair}"
    );

    let _ = client.child.kill();
    let _ = std::fs::remove_dir_all(&dir);
}

/// A client that sends file events is asked for them under its workspace
/// folder, and the server reads an edit on disk once the event names the file.
/// A client that cannot send them has every edit on disk read.
#[test]
fn a_disk_edit_is_read_after_its_event_or_always_without_events() {
    for events in [true, false] {
        let dir =
            std::env::temp_dir().join(format!("vyrn-lsp-watch-{events}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let slash = |p: &std::path::Path| p.to_string_lossy().replace('\\', "/");
        let lib = dir.join("lib.vyrn");
        std::fs::write(
            &lib,
            "export fn double(x: Int64) -> Int64 {\n    return x * 2\n}\n",
        )
        .unwrap();
        let root_text =
            "import { double } from \"./lib\"\n\nfn main() -> Int64 {\n    return double(21)\n}\n";
        let uri = format!("file:///{}", slash(&dir.join("main.vyrn")));
        std::fs::write(dir.join("main.vyrn"), root_text).unwrap();

        let mut client = LspClient::spawn().expect("spawn vyrn-lsp");
        let caps = match events {
            true => serde_json::json!({ "workspace": { "didChangeWatchedFiles": {
                "dynamicRegistration": true, "relativePatternSupport": true
            } } }),
            false => serde_json::json!({}),
        };
        let init_id = serde_json::json!(1);
        client.send(&serde_json::json!({
            "jsonrpc": "2.0", "id": init_id, "method": "initialize",
            "params": { "capabilities": caps, "processId": null, "workspaceFolders": [
                { "uri": format!("file:///{}", slash(&dir)), "name": "w" }
            ] }
        }));
        let _ = client.read_response(&init_id);
        client
            .send(&serde_json::json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }));
        if events {
            let register = client.read_notification("client/registerCapability");
            let pattern = &register["params"]["registrations"][0]["registerOptions"]["watchers"][0]
                ["globPattern"];
            assert_eq!(pattern["pattern"], "**/*", "{register}");
            client.send(&serde_json::json!({
                "jsonrpc": "2.0", "id": register["id"], "result": null
            }));
        }
        let mut version = 1;
        let mut analyze = |client: &mut LspClient| {
            let method = if version == 1 { "didOpen" } else { "didChange" };
            client.send(&serde_json::json!({
                "jsonrpc": "2.0", "method": format!("textDocument/{method}"),
                "params": {
                    "textDocument": {
                        "uri": uri.clone(), "languageId": "vyrn", "version": version,
                        "text": root_text
                    },
                    "contentChanges": [ { "text": root_text } ]
                }
            }));
            version += 1;
            let notif = client.read_notification("textDocument/publishDiagnostics");
            notif["params"]["diagnostics"].as_array().unwrap().len()
        };
        assert_eq!(analyze(&mut client), 0, "the program starts clean");

        let text = "export fn double(x: Int64) -> String {\n    return \"a\"\n}\n";
        std::fs::write(&lib, text).unwrap();
        let without_event = analyze(&mut client);
        if events {
            assert_eq!(
                without_event, 0,
                "no event, so the server keeps what it read"
            );
            client.send(&serde_json::json!({
                "jsonrpc": "2.0", "method": "workspace/didChangeWatchedFiles",
                "params": { "changes": [ { "uri": format!("file:///{}", slash(&lib)), "type": 2 } ] }
            }));
            assert_ne!(analyze(&mut client), 0, "the event names the edited file");
        } else {
            assert_ne!(
                without_event, 0,
                "a client without events has the disk read"
            );
        }
        drop(client);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

// What each line costs: inlay hints and `vyrn/costLenses`, over `vyrn why --cost`'s rows.

/// The directory the servers and this process save profiles in, so no test reads the profiles
/// the machine's user has saved. Each server gets it on its own command line: `set_var` beside
/// another test thread's spawn decides by scheduling which servers inherit it.
fn profile_dir() -> &'static std::path::Path {
    static DIR: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
    DIR.get_or_init(|| {
        let dir = std::env::temp_dir().join(format!("vyrn-lsp-cost-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    })
}

/// Opens `path` with `text` in a fresh server that draws its hints in words, and waits for its
/// diagnostics, which must be empty.
fn open_for_cost(path: &std::path::Path, text: &str) -> (LspClient, String) {
    open_with_style(path, text, "full")
}

/// [`open_for_cost`] with the `hintStyle` initialization option `style`.
fn open_with_style(path: &std::path::Path, text: &str, style: &str) -> (LspClient, String) {
    let spawned = LspClient::spawn().expect("spawn vyrn-lsp");
    let mut client = handshake_with(spawned, serde_json::json!({ "hintStyle": style }));
    let uri = file_uri(path);
    did_open(&mut client, &uri, "vyrn", text);
    let diags = read_diags_for(&mut client, "");
    assert_eq!(diags["params"]["diagnostics"], serde_json::json!([]));
    (client, uri)
}

/// The cost hints of `uri` as `line label` rows, 1-based: the hints that carry a tooltip.
fn cost_hints(client: &mut LspClient, uri: &str) -> Vec<String> {
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "id": 90, "method": "textDocument/inlayHint",
        "params": { "textDocument": { "uri": uri }, "range": {
            "start": { "line": 0, "character": 0 }, "end": { "line": 100000, "character": 0 } } }
    }));
    let resp = client.read_response(&serde_json::json!(90));
    let all = resp["result"].as_array().expect("hints");
    (all.iter())
        .filter(|h| h.get("tooltip").is_some())
        .map(|h| {
            let line = h["position"]["line"].as_u64().unwrap() + 1;
            format!("{line} {}", h["label"].as_str().unwrap())
        })
        .collect()
}

/// The lenses of `uri` as `line title` rows, 1-based.
fn cost_lenses(client: &mut LspClient, uri: &str) -> Vec<String> {
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "id": 91, "method": "vyrn/costLenses",
        "params": { "textDocument": { "uri": uri } }
    }));
    let resp = client.read_response(&serde_json::json!(91));
    (resp["result"].as_array().expect("lenses").iter())
        .map(|l| {
            format!(
                "{} {}",
                l["line"].as_u64().unwrap() + 1,
                l["title"].as_str().unwrap()
            )
        })
        .collect()
}

/// `text` with the document each `vyrn._showWhy` link opens named from the
/// repository's root, which stands elsewhere on each machine.
fn from_root(text: &str) -> String {
    const ARGS: &str = "vyrn._showWhy?%5B%22";
    let mut parts = text.split(ARGS);
    let mut out = parts.next().unwrap_or_default().to_string();
    for part in parts {
        let at = part.find("examples/").expect("a link to an example");
        out += ARGS;
        out += &part[at..];
    }
    out
}

/// Holds `rows` equal to `tests/cost/<name>.txt`; `VYRN_PIN=write` rewrites it.
fn holds_pin(name: &str, rows: &[String]) {
    let pin =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/cost/{name}.txt"));
    let got = from_root(&rows.join("\n")) + "\n";
    if std::env::var("VYRN_PIN").is_ok_and(|v| v == "write") {
        std::fs::write(&pin, &got).expect("write the pin");
        return;
    }
    let want = std::fs::read_to_string(&pin).unwrap_or_default();
    assert_eq!(
        got, want,
        "tests/cost/{name}.txt has moved; rewrite it with VYRN_PIN=write"
    );
}

/// `path` made absolute with its `..` resolved, without the `\\?\` prefix `canonicalize` gives on
/// Windows, which no `file:` URI spells.
fn plain(path: &std::path::Path) -> std::path::PathBuf {
    let full = path.canonicalize().unwrap();
    full.to_string_lossy().trim_start_matches(r"\\?\").into()
}

fn knucleotide() -> (std::path::PathBuf, String) {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/knucleotide.vyrn");
    let text = std::fs::read_to_string(&path).expect("examples/knucleotide.vyrn");
    (plain(&path), text)
}

/// The line of knucleotide's `push` into a word, counted from 0: it grows, divides and
/// keeps a check.
fn push_line(text: &str) -> usize {
    (text.lines())
        .position(|l| l.contains("w.push(alphabet["))
        .expect("the push")
}

/// A line that allocates, copies, grows or keeps a check ends in a hint; the rows are
/// `tests/cost/knucleotide.txt`'s of the CLI.
#[test]
fn knucleotide_lines_carry_their_cost_as_hints() {
    let (path, text) = knucleotide();
    let (mut client, uri) = open_for_cost(&path, &text);
    holds_pin("knucleotide-hints", &cost_hints(&mut client, &uri));
}

/// A kept check's hint names the check in plain words, and the tooltip says in Markdown why it
/// stays.
#[test]
fn a_kept_check_hint_says_why_it_stays() {
    let (path, text) = knucleotide();
    let at = push_line(&text);
    let (mut client, uri) = open_for_cost(&path, &text);
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "id": 92, "method": "textDocument/inlayHint",
        "params": { "textDocument": { "uri": uri }, "range": {
            "start": { "line": at, "character": 0 }, "end": { "line": at + 1, "character": 0 } } }
    }));
    let resp = client.read_response(&serde_json::json!(92));
    let hint = &resp["result"].as_array().expect("hints")[0];
    assert_eq!(hint["label"], "push may allocate, index checked");
    assert_eq!(hint["tooltip"]["kind"], "markdown");
    let tip = hint["tooltip"]["value"].as_str().unwrap();
    let made = at - 1;
    assert!(
        tip.contains(&format!("the result of `modulusOf(..)` at line {made}")),
        "{tip}"
    );
}

/// Without a profile, no function has a run's lens: the line hints say what each line costs,
/// and a lens states only an inferred contract.
#[test]
fn without_a_profile_no_function_has_a_runs_lens() {
    let (path, text) = knucleotide();
    let (mut client, uri) = open_for_cost(&path, &text);
    assert_eq!(cost_lenses(&mut client, &uri), ["17 always: result >= 0"]);
}

/// `word` renders a number into a String and concatenates: 3 blocks, 40 bytes per call.
const WORD: &str = r#"fn word(n: Int64) -> String {
    return "w\{n}"
}

fn main() -> Int64 {
    print(word(7))
    return 0
}
import { print } from "std/io"
"#;

/// Saves a profile of `WORD` at `path`, as `vyrn run --profile` would, stamped with `text`.
fn save_word_profile(path: &std::path::Path, text: &str) {
    // The test binary sits one directory deeper than the server, where `std` is not found.
    let std = plain(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../std"));
    let opts = vyrn_frontend::loader::LoadOptions {
        std_root: Some(std.to_string_lossy().into_owned()),
        ..Default::default()
    };
    let slash = path.to_string_lossy().replace('\\', "/");
    let linker = Some((
        &*slash,
        &opts,
        &vyrn_frontend::loader::DiskResolver as &dyn vyrn_frontend::loader::ModuleResolver,
    ));
    let hashes =
        vyrn_frontend::analyze_judged(text, linker, None, &vyrn_lower::JUDGE).module_hashes;
    let mut run = vyrn_lower::profile::Profile::new(&["operations", "blocks", "bytes"]);
    let root = path.to_string_lossy().into_owned();
    let func = run.func(vyrn_lower::profile::Func {
        name: "word".to_string(),
        file: Some(root.clone()),
        line: 1,
    });
    run.nodes.push(vyrn_lower::profile::Node {
        func,
        caller: None,
        own: vec![200, 3, 40],
    });
    run.lines.push(vyrn_lower::profile::Line {
        func,
        line: 2,
        what: "allocates".to_string(),
        text: String::new(),
        own: vec![0, 3, 40],
    });
    run.stamp = vyrn_lower::profile::stamp(text, &hashes);
    run.root = root;
    vyrn_lower::profile::save(profile_dir(), run);
}

fn word_file(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("vyrn-lsp-cost-word-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("word.vyrn");
    std::fs::write(&path, WORD).unwrap();
    plain(&path)
}

/// Each inferred contract a whole-body proof reads has a lens above its function, which says
/// the facts its signature does not: `lead` states one of its two.
#[test]
fn each_inferred_contract_has_a_lens_on_its_item() {
    let dir = std::env::temp_dir().join(format!("vyrn-lsp-contracts-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let text = "import { print } from \"std/io\"

fn third(xs: Array<Int64>, i: Int64) -> Int64 {
    return xs[i]
}

/// The last index of `xs` at most `i`, or -1 where `xs` is empty.
fn below(xs: Array<Int64>, i: Int64) -> Int64 {
    if i < 0 {
        return -1
    }
    if i < xs.length {
        return i
    }
    return xs.length - 1
}

fn lead(xs: Array<Int64>, i: Int64) -> Int64 where value < xs.length {
    return below(xs, i)
}

fn main() -> Int64 {
    let mut xs: Array<Int64> = []
    xs.push(3)
    xs.push(1)
    xs.push(4)
    print(lead(xs, 1).toString())
    if xs.length == 3 {
        print(third(xs, 2).toString())
    }
    let k = below(xs, 7)
    if k >= 0 {
        print(xs[k].toString())
    }
    return 0
}
";
    std::fs::write(dir.join("contracts.vyrn"), text).unwrap();
    let path = plain(&dir.join("contracts.vyrn"));
    let (mut client, uri) = open_for_cost(&path, text);
    assert_eq!(
        cost_lenses(&mut client, &uri),
        [
            "3 always: i < xs.length and i >= 1 and xs.length >= 1",
            "8 always: result < xs.length and result >= -1",
            "18 always: result >= -1",
        ]
    );
}

/// When the source matches the saved profile, the line and the function show the run's blocks.
#[test]
fn a_fresh_profile_adds_the_runs_blocks() {
    let path = word_file("fresh");
    save_word_profile(&path, WORD);
    let (mut client, uri) = open_for_cost(&path, WORD);
    assert_eq!(
        cost_hints(&mut client, &uri),
        ["2 allocates String x2 \u{b7} 3 blocks"]
    );
    assert_eq!(
        cost_lenses(&mut client, &uri),
        ["1 last run: 100.0% of operations, 100.0% its own \u{b7} 3 blocks"]
    );
}

/// When the buffer differs from the saved profile's source, no count shows and one lens says so.
#[test]
fn an_edited_buffer_makes_the_profile_stale() {
    let path = word_file("stale");
    save_word_profile(&path, WORD);
    let (mut client, uri) = open_for_cost(&path, &format!("{WORD}\n"));
    let hints = cost_hints(&mut client, &uri);
    assert!(hints.iter().all(|h| !h.contains("blocks")), "{hints:?}");
    let lenses = cost_lenses(&mut client, &uri);
    assert!(lenses[0].contains("profile stale"), "{lenses:?}");
    assert!(lenses.iter().all(|l| !l.contains("last run")), "{lenses:?}");
}

/// The compact cost hints of `uri`, the hints whose label is a glyph between thin spaces: per
/// hint, its line, its glyph and its Markdown hover.
fn compact_hints(client: &mut LspClient, uri: &str) -> Vec<(u64, String, String)> {
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "id": 93, "method": "textDocument/inlayHint",
        "params": { "textDocument": { "uri": uri }, "range": {
            "start": { "line": 0, "character": 0 }, "end": { "line": 100000, "character": 0 } } }
    }));
    let resp = client.read_response(&serde_json::json!(93));
    (resp["result"].as_array().expect("hints").iter())
        .filter(|h| h.get("tooltip").is_some())
        .map(|h| {
            let line = h["position"]["line"].as_u64().unwrap() + 1;
            let label = h["label"].as_str().unwrap().to_string();
            (
                line,
                label,
                h["tooltip"]["value"].as_str().unwrap().to_string(),
            )
        })
        .collect()
}

/// A `=~` over a pattern with a backreference has a glyph of its own, whose hover says it
/// backtracks.
#[test]
fn a_backtracking_match_has_its_glyph() {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../vyrn-cli/tests/cost/traps.vyrn");
    let text = std::fs::read_to_string(&path).expect("tests/cost/traps.vyrn");
    let (mut client, uri) = open_with_style(&plain(&path), &text, "compact");
    let hints = compact_hints(&mut client, &uri);
    let line: Vec<&(u64, String, String)> = hints.iter().filter(|h| h.0 == 48).collect();
    assert_eq!(line.len(), 1, "{hints:?}");
    assert!(line[0].1.contains('\u{21bb}'), "{line:?}");
    assert!(
        line[0]
            .2
            .contains("this pattern's time can grow exponentially"),
        "{line:?}"
    );
}

/// In the compact style each row is a glyph with its count; the rows are the full style's.
#[test]
fn knucleotide_lines_carry_their_cost_as_glyphs() {
    let (path, text) = knucleotide();
    let (mut client, uri) = open_with_style(&path, &text, "compact");
    let hints = compact_hints(&mut client, &uri);
    let rows: Vec<String> = (hints.iter()).map(|h| format!("{} {}", h.0, h.1)).collect();
    holds_pin("knucleotide-compact", &rows);
}

/// A proof glyph's hover resolves on demand to the facts its proofs rest on, each with a link to
/// the line that makes it true, and `vyrn/whyLine` answers the proofs as `vyrn why --proofs`
/// prints them. A hint without proofs resolves to itself.
#[test]
fn a_proof_glyph_resolves_to_the_facts_it_rests_on() {
    let (path, text) = knucleotide();
    let at = push_line(&text);
    let (mut client, uri) = open_with_style(&path, &text, "compact");
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "id": 94, "method": "textDocument/inlayHint",
        "params": { "textDocument": { "uri": uri }, "range": {
            "start": { "line": at, "character": 0 }, "end": { "line": at + 1, "character": 0 } } }
    }));
    let resp = client.read_response(&serde_json::json!(94));
    let hints = resp["result"].as_array().expect("hints");
    let proofs: Vec<&serde_json::Value> = (hints.iter())
        .filter(|h| h["position"]["line"] == at && !h["data"].is_null())
        .collect();
    assert!(!proofs.is_empty(), "{hints:?}");
    let hint = proofs[0].clone();
    let kept = (hints.iter())
        .find(|h| h["label"] == "?")
        .expect("the kept check");
    assert!(
        hint["label"].as_str().unwrap().contains('\u{21d2}'),
        "{hint}"
    );
    assert_eq!(hint["data"]["at"][0], at + 1);
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "id": 95, "method": "inlayHint/resolve", "params": hint
    }));
    let resolved = client.read_response(&serde_json::json!(95));
    let tip = resolved["result"]["tooltip"]["value"].as_str().unwrap();
    let link = format!("`d >= 1`: [line {at}]({uri}#L{at})");
    let paragraphs: Vec<&str> = tip.split("\n\n").collect();
    assert_eq!(paragraphs[0], "**\u{21d2} Always safe, no check needed**");
    assert_eq!(paragraphs[1], link);
    assert!(paragraphs[2].starts_with("[Show full proof](command:vyrn._showWhy?"));
    assert_eq!(paragraphs.len(), 3, "{tip}");
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "id": 96, "method": "inlayHint/resolve", "params": kept
    }));
    assert_eq!(
        &client.read_response(&serde_json::json!(96))["result"],
        kept
    );
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "id": 97, "method": "vyrn/whyLine", "params": { "uri": uri, "line": at + 1 }
    }));
    let full = client.read_response(&serde_json::json!(97));
    let full = full["result"].as_str().unwrap();
    assert!(
        full.contains(&format!("\n   {}  division check: `d >= 1`\n", at + 1)),
        "{full}"
    );
    assert!(full.contains(&format!("test on line {at}, true")), "{full}");
    assert!(full.contains("index check: it needs"), "{full}");
}

/// Each expression a fact is about has its own hint after it, whose hover holds the facts that
/// end there: a bold title that says the result and the loops, a line per reason, the fix, and
/// a link to all of it at the end.
#[test]
fn each_costly_expression_has_its_own_hint() {
    let (path, text) = knucleotide();
    let at = push_line(&text);
    let (mut client, uri) = open_with_style(&path, &text, "compact");
    let hints = compact_hints(&mut client, &uri);
    let line: Vec<&(u64, String, String)> = hints.iter().filter(|h| h.0 == at as u64 + 1).collect();
    let labels: Vec<&str> = line.iter().map(|h| h.1.as_str()).collect();
    assert_eq!(
        labels,
        ["\u{21d2}\u{b2}", "\u{21d2}", "?", "\u{2197}"],
        "{line:?}"
    );
    assert!(line[0]
        .2
        .starts_with("**\u{21d2} Always safe, no check needed**\n\n[Show full proof]"));
    let grow = &line[3].2;
    assert!(
        grow.starts_with(
            "**\u{2197} Allocates when it runs out of room, in a loop**\n\n`push(..)`\n\nFix: `reserve`"
        ),
        "{grow}"
    );
    let ends = [
        "Show full proof",
        "Show full proof",
        "Show full reason",
        "Show all costs",
    ];
    for ((_, _, tip), end) in line.iter().zip(ends) {
        let last = tip.rsplit("\n\n").next().unwrap();
        assert!(last.starts_with(&format!("[{end}](command:vyrn.")), "{tip}");
    }
}

/// Every line's hover in the compact style, the document's URI written `URI`.
#[test]
fn knucleotide_line_hovers_hold_their_pin() {
    let (path, text) = knucleotide();
    let (mut client, uri) = open_with_style(&path, &text, "compact");
    let rows: Vec<String> = (compact_hints(&mut client, &uri).iter())
        .map(|h| format!("{} {}\n{}\n", h.0, h.1, h.2.replace(uri.as_str(), "URI")))
        .collect();
    holds_pin("knucleotide-hovers", &rows);
}

/// A hover inside a costly expression answers the hint after the innermost one that holds it,
/// after the name's own hover, and its range is that expression's.
#[test]
fn a_hover_on_a_costly_expression_answers_its_row_with_its_range() {
    let (path, text) = knucleotide();
    let at = push_line(&text);
    let (mut client, uri) = open_with_style(&path, &text, "compact");
    let line = text.lines().nth(at).unwrap();
    let mut answer = |needle: &str| {
        let ch = line.find(needle).unwrap() as u32;
        let id = serde_json::json!(format!("cost-hover-{ch}"));
        client.send(&serde_json::json!({
            "jsonrpc": "2.0", "id": id, "method": "textDocument/hover",
            "params": { "textDocument": { "uri": uri }, "position": { "line": at, "character": ch } }
        }));
        let resp = client.read_response(&id);
        let range = &resp["result"]["range"];
        let (a, b) = (
            range["start"]["character"].as_u64().unwrap(),
            range["end"]["character"].as_u64().unwrap(),
        );
        let value = resp["result"]["contents"]["value"]
            .as_str()
            .unwrap()
            .to_string();
        (line[a as usize..b as usize].to_string(), value)
    };
    let (held, value) = answer("alphabet");
    assert_eq!(held, "alphabet[(key / d) % 4]");
    let (name, cost) = value
        .split_once("\n\n---\n\n")
        .expect("the name's hover, then the row's");
    assert!(name.contains("alphabet"), "{name}");
    assert!(
        cost.starts_with("**? Checked when this runs, in a loop**"),
        "{cost}"
    );
    assert!(
        cost.contains("\n\n[Show full reason](command:vyrn._showWhy?"),
        "{cost}"
    );
    let (held, value) = answer("push");
    assert_eq!(held, "w.push(alphabet[(key / d) % 4])");
    assert!(
        value.contains("**\u{2197} Allocates when it runs out of room"),
        "{value}"
    );
}

/// `vyrn/costRows` of `uri`.
fn cost_rows(client: &mut LspClient, uri: &str) -> Vec<serde_json::Value> {
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "id": 96, "method": "vyrn/costRows", "params": { "uri": uri }
    }));
    let resp = client.read_response(&serde_json::json!(96));
    resp["result"].as_array().expect("cost rows").clone()
}

/// The rows of `vyrn/costRows` over knucleotide, one JSON object a line, the document's URI
/// written `URI`.
#[test]
fn knucleotide_cost_rows_hold_their_pin() {
    let (path, text) = knucleotide();
    let (mut client, uri) = open_with_style(&path, &text, "compact");
    let rows: Vec<String> = (cost_rows(&mut client, &uri).iter())
        .map(|r| r.to_string().replace(uri.as_str(), "URI"))
        .collect();
    holds_pin("knucleotide-rows", &rows);
}

/// A client that draws decorations gets the rows and the capability, and no cost hint.
#[test]
fn a_decorations_client_gets_cost_rows_and_no_cost_hints() {
    let (path, text) = knucleotide();
    let at = push_line(&text);
    let mut client = LspClient::spawn().expect("spawn vyrn-lsp");
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "id": 1, "method": "initialize",
        "params": { "capabilities": {}, "processId": null,
                    "initializationOptions": { "costRendering": "decorations" } }
    }));
    let init = client.read_response(&serde_json::json!(1));
    assert_eq!(
        init["result"]["capabilities"]["experimental"]["vyrn/costRows"],
        true
    );
    client.send(&serde_json::json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }));
    let uri = file_uri(&path);
    did_open(&mut client, &uri, "vyrn", &text);
    let _ = read_diags_for(&mut client, "");
    assert_eq!(compact_hints(&mut client, &uri), Vec::new());
    let rows = cost_rows(&mut client, &uri);
    let row = (rows.iter())
        .find(|r| r["line"] == at && r["glyph"] == "?")
        .expect("the kept check");
    assert_eq!(row["count"], 1);
    let span = &row["spans"][0];
    let line = text.lines().nth(at).unwrap();
    let (a, b) = (
        span["start"]["character"].as_u64().unwrap(),
        span["end"]["character"].as_u64().unwrap(),
    );
    assert_eq!(&line[a as usize..b as usize], "alphabet[(key / d) % 4]");
    assert!(
        row["hover"]
            .as_str()
            .unwrap()
            .contains("\n\n[Show full reason](command:vyrn._showWhy?"),
        "{row}"
    );
}

/// After a fresh profile the line ends in the blocks the run made there, after the glyph of
/// the allocating expression.
#[test]
fn a_fresh_profile_adds_a_last_run_glyph() {
    let path = word_file("compact");
    save_word_profile(&path, WORD);
    let (mut client, uri) = open_with_style(&path, WORD, "compact");
    let hints = compact_hints(&mut client, &uri);
    let glyphs: Vec<(u64, &str)> = hints.iter().map(|h| (h.0, h.1.as_str())).collect();
    assert_eq!(glyphs, [(2, "\u{229e}"), (2, "\u{229e}"), (2, "\u{d7}3")]);
    let run = &hints[2].2;
    assert!(
        run.starts_with("**\u{d7} Allocated 3 times in the last run**\n\n40 bytes"),
        "{run}"
    );
}

/// Each publish names the version of the text it describes, so a client can drop one
/// for a text it has since changed.
#[test]
fn diagnostics_carry_the_version_of_the_text_they_describe() {
    let dir = std::env::temp_dir().join(format!("vyrn-lsp-version-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("v.vyrn");
    std::fs::write(&path, "fn main() -> Int64 { return 0 }\n").unwrap();
    let uri = file_uri(&plain(&path));
    let mut client = spawn_client();
    did_open(
        &mut client,
        &uri,
        "vyrn",
        "fn main() -> Int64 { return 0 }\n",
    );
    assert_eq!(
        read_diags_for(&mut client, "v.vyrn")["params"]["version"],
        1
    );
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "method": "textDocument/didChange",
        "params": {
            "textDocument": { "uri": uri, "version": 7 },
            "contentChanges": [ { "text": "fn main() -> Int64 { return x }\n" } ]
        }
    }));
    assert_eq!(
        read_diags_for(&mut client, "v.vyrn")["params"]["version"],
        7
    );
    drop(client);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A diagnostic's code is the name of the rule that states it.
#[test]
fn a_diagnostics_code_is_its_rule() {
    let mut client = spawn_client();
    let src = "fn main() -> Int64 { return x }\n";
    did_open(&mut client, "file:///coded.vyrn", "vyrn", src);
    let d = read_diags_for(&mut client, "coded.vyrn");
    assert_eq!(d["params"]["diagnostics"][0]["code"], "UnknownVariable");
}

// Class intelligence from every source: the component's own block, a sheet a
// layout links, a manifest glob, and the theme's alphabet.
const CLS_APP: &str = "import { components } from \"std/vyx\"\n\
    import { widget } from components(\"./comp\")\n\
    fn main() -> Int64 { return 0 }\n";

const CLS_VYX: &str = "<template>\n\
    <div class=\"own  from-link from-glob\"><b :class='\"own\"'>x</b></div>\n\
    </template>\n\
    <style>\n\
    .own { color: red; }\n\
    </style>\n";

/// An app whose component `comp/Widget.vyx` is `vyx` and whose root imports it
/// through `app`, with a sheet its layout links and a sheet its manifest globs.
fn classes_scratch(app: &str, vyx: &str, theme: Option<&str>) -> (LspClient, String) {
    let n = SCRATCH_COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("vyrn_lsp_classes_{}_{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for d in ["comp", "css", "public", "routes"] {
        std::fs::create_dir_all(dir.join(d)).unwrap();
    }
    std::fs::write(
        dir.join("vyrn.von"),
        r#"import type { Project } from "std/project"
Project { stylesheets: ["css/*.css"] }
"#,
    )
    .unwrap();
    std::fs::write(dir.join("css/globbed.css"), ".from-glob { a: b; }\n").unwrap();
    std::fs::write(dir.join("public/linked.css"), "\n.from-link { a: b; }\n").unwrap();
    std::fs::write(
        dir.join("routes/layout.vyx"),
        "<script>\nimport { Head, stylesheet } from \"std/web/pages\"\nexport fn head() -> Head {\n    return Head { title: None, root: [], nodes: [stylesheet(\"/linked.css\")] }\n}\n</script>\n<template>\n<div><slot/></div>\n</template>\n",
    )
    .unwrap();
    if let Some(t) = theme {
        std::fs::write(dir.join("theme.json"), t).unwrap();
    }
    std::fs::write(dir.join("comp/Widget.vyx"), vyx).unwrap();
    std::fs::write(dir.join("app.vyrn"), app).unwrap();
    let mut client = spawn_client();
    let app_uri = file_uri(&dir.join("app.vyrn"));
    did_open(&mut client, &app_uri, "vyrn", app);
    let _ = read_diags_for(&mut client, "Widget.vyx");
    let uri = file_uri(&dir.join("comp/Widget.vyx"));
    did_open(&mut client, &uri, "vyx", vyx);
    (client, uri)
}

/// The detail of the item `label` among `items`, and its index.
fn offered(items: &[(String, String)], label: &str) -> (usize, String) {
    let i = items
        .iter()
        .position(|(l, _)| l == label)
        .unwrap_or_else(|| panic!("{label} not offered: {items:?}"));
    (i, items[i].1.clone())
}

#[test]
fn a_class_completes_from_the_components_own_block() {
    let (mut client, uri) = classes_scratch(CLS_APP, CLS_VYX, None);
    let (l, c) = pos_after(CLS_VYX, "own ");
    let items = completion_details(&mut client, &uri, l, c);
    let (own, detail) = offered(&items, "own");
    assert_eq!(detail, "local — Widget.vyx:5", "{items:?}");
    assert!(
        own < offered(&items, "from-link").0,
        "local first: {items:?}"
    );
    let (l, c) = pos_after(CLS_VYX, ":class='\"o");
    assert_eq!(
        offered(&completion_details(&mut client, &uri, l, c), "own").1,
        "local — Widget.vyx:5"
    );
    let _ = client.child.kill();
}

#[test]
fn a_class_completes_from_a_sheet_a_layout_links() {
    let (mut client, uri) = classes_scratch(CLS_APP, CLS_VYX, None);
    let (l, c) = pos_after(CLS_VYX, "own ");
    let items = completion_details(&mut client, &uri, l, c);
    let (link, detail) = offered(&items, "from-link");
    assert_eq!(detail, "global — linked.css:2", "{items:?}");
    assert!(
        link < offered(&items, "from-glob").0,
        "a linked sheet before a glob: {items:?}"
    );
    let _ = client.child.kill();
}

#[test]
fn a_class_completes_from_a_stylesheets_glob() {
    let (mut client, uri) = classes_scratch(CLS_APP, CLS_VYX, None);
    let (l, c) = pos_after(CLS_VYX, "own ");
    let items = completion_details(&mut client, &uri, l, c);
    assert_eq!(
        offered(&items, "from-glob").1,
        "global — globbed.css:1",
        "{items:?}"
    );
    let _ = client.child.kill();
}

#[test]
fn a_class_completes_from_the_theme_after_the_sheets() {
    let app = "import { components } from \"std/vyx\"\n\
        import { widget } from components(\"./comp\", \"\", \"./theme.json\")\n\
        fn main() -> Int64 { return 0 }\n";
    let vyx = "<template>\n<div class=\"own  p-2\">x</div>\n</template>\n<style>\n.own { color: red; }\n</style>\n";
    let theme = "{ \"spacing\": { \"2\": \"0.5rem\" }, \"safelist\": [\"own\"] }";
    let (mut client, uri) = classes_scratch(app, vyx, Some(theme));
    let (l, c) = pos_after(vyx, "own ");
    let items = completion_details(&mut client, &uri, l, c);
    let (own, detail) = offered(&items, "own");
    assert_eq!(detail, "local — Widget.vyx:5", "{items:?}");
    let (p2, _) = offered(&items, "p-2");
    assert!(own < p2, "the sheets before the theme: {items:?}");
    assert_eq!(
        items.iter().filter(|(l, _)| l == "own").count(),
        1,
        "{items:?}"
    );
    let _ = client.child.kill();
}

#[test]
fn a_class_hovers_with_each_rule_and_jumps_to_the_first() {
    let (mut client, uri) = classes_scratch(CLS_APP, CLS_VYX, None);
    let (l, c) = pos_after(CLS_VYX, "class=\"ow");
    let v = hover_value(&mut client, &uri, l, c).expect("hover on a local class");
    assert!(v.contains(".own { color: red; }"), "{v}");
    assert!(v.contains("— local comp/Widget.vyx:5"), "{v}");
    let target = definition_target(&mut client, &uri, l, c).expect("a local rule");
    assert!(target.ends_with("comp/Widget.vyx"), "{target}");
    let (l, c) = pos_after(CLS_VYX, "from-li");
    let v = hover_value(&mut client, &uri, l, c).expect("hover on a linked class");
    assert!(v.contains("— global public/linked.css:2"), "{v}");
    let target = definition_target(&mut client, &uri, l, c).expect("a linked rule");
    assert!(target.ends_with("public/linked.css"), "{target}");
    let _ = client.child.kill();
}

/// A `.syntax` file is read by `std/generator/grammar`, the languages map's default row:
/// the loader's refusal at its line, then definition, hover, completion and
/// colour from the grammar's companion and the format grammar.
#[test]
fn a_grammar_file_is_served_through_its_language_module() {
    let n = SCRATCH_COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("vyrn_lsp_grammar_{}_{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("g.syntax");
    let uri = file_uri(&path);
    let mut client = spawn_client();
    let broken = "expect ^E\nfile = ( 'x'\n";
    std::fs::write(&path, broken).unwrap();
    did_open(&mut client, &uri, "syntax", broken);
    let diags = read_diags_for(&mut client, "g.syntax");
    let line = diags.pointer("/params/diagnostics/0/range/start/line");
    assert_eq!(line, Some(&serde_json::json!(1)), "{diags}");
    let good = "expect ^E\nfile = item*\nitem = name / 'x'\nname = [a-z]+\n";
    std::fs::write(&path, good).unwrap();
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "method": "textDocument/didChange",
        "params": { "textDocument": { "uri": uri, "version": 2 }, "contentChanges": [{ "text": good }] }
    }));
    let diags = read_diags_for(&mut client, "g.syntax");
    assert_eq!(
        diags.pointer("/params/diagnostics"),
        Some(&serde_json::json!([])),
        "{diags}"
    );
    let mut ask = |id: i64, method: &str, line: u32, character: u32| {
        let id = serde_json::json!(id);
        let at = serde_json::json!({ "textDocument": { "uri": uri }, "position": { "line": line, "character": character } });
        client.send(
            &serde_json::json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": at }),
        );
        client.read_response(&id)
    };
    let definition = ask(2, "textDocument/definition", 1, 8);
    let start = definition.pointer("/result/range/start/line");
    assert_eq!(start, Some(&serde_json::json!(2)), "{definition}");
    let hover = ask(3, "textDocument/hover", 2, 8);
    assert!(hover.to_string().contains("name = [a-z]+"), "{hover}");
    let completion = ask(4, "textDocument/completion", 3, 0).to_string();
    for label in ["\"item\"", "\"name\"", "\"eof\""] {
        assert!(completion.contains(label), "{label}: {completion}");
    }
    let tokens = ask(5, "textDocument/semanticTokens/full", 0, 0);
    let data = tokens.pointer("/result/data").and_then(|d| d.as_array());
    assert!(data.is_some_and(|d| d.len() >= 5 * 8), "{tokens}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A project's own language file, `examples/dsl/orders.calc`, is read by the
/// module its `vyrn.von` names: colour from the grammar, a broken line refused
/// in the catalogue's sentence by the written parser's `reportLedger`, and an
/// edit of the grammar reads the open document again.
#[test]
fn a_project_language_file_is_coloured_and_refused_through_its_grammar() {
    let n = SCRATCH_COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("vyrn_lsp_dsl_{}_{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("calc.errors")).unwrap();
    let example = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/dsl");
    for name in [
        "vyrn.von",
        "calc.vyrn",
        "calc.syntax",
        "calc.errors/en.json",
        "calc.svg",
        "orders.calc",
    ] {
        std::fs::copy(example.join(name), dir.join(name)).unwrap();
    }
    let uri = file_uri(&dir.join("orders.calc"));
    let mut client = spawn_client();
    let orders = std::fs::read_to_string(dir.join("orders.calc")).unwrap();
    did_open(&mut client, &uri, "calc", &orders);
    let diags = read_diags_for(&mut client, "orders.calc");
    let none = diags.pointer("/params/diagnostics");
    assert_eq!(none, Some(&serde_json::json!([])), "{diags}");
    let id = serde_json::json!(2);
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "id": id, "method": "textDocument/semanticTokens/full",
        "params": { "textDocument": { "uri": uri } }
    }));
    let tokens = client.read_response(&id);
    // A comment, then a keyword, and a number on each of the three lines.
    let data = tokens.pointer("/result/data").and_then(|d| d.as_array());
    assert_eq!(data.map(Vec::len), Some(5 * 7), "{tokens}");
    let broken = "pay rent 1200\npay power x\n";
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "method": "textDocument/didChange",
        "params": { "textDocument": { "uri": uri, "version": 2 }, "contentChanges": [{ "text": broken }] }
    }));
    let diags = read_diags_for(&mut client, "orders.calc");
    let first = diags.pointer("/params/diagnostics/0");
    let at = first.and_then(|d| d.pointer("/range/start"));
    assert_eq!(
        at,
        Some(&serde_json::json!({ "line": 1, "character": 10 })),
        "{diags}"
    );
    let message = first
        .and_then(|d| d.pointer("/message"))
        .and_then(|m| m.as_str());
    // The report sits at the user's line, so it carries no note.
    let said = "a ledger line cannot hold `x` here";
    assert_eq!(message, Some(said), "{diags}");
    let grammar = std::fs::read_to_string(dir.join("calc.syntax")).unwrap();
    let grammar = grammar.replace("'pay'", "'give'");
    std::fs::write(dir.join("calc.syntax"), &grammar).unwrap();
    did_open(
        &mut client,
        &file_uri(&dir.join("calc.syntax")),
        "syntax",
        &grammar,
    );
    let diags = read_diags_for(&mut client, "orders.calc");
    let at = diags.pointer("/params/diagnostics/0/range/start");
    assert_eq!(
        at,
        Some(&serde_json::json!({ "line": 0, "character": 0 })),
        "{diags}"
    );
    let _ = client.child.kill();
    let _ = std::fs::remove_dir_all(&dir);
}

/// A string literal that crosses into an island type is coloured by its
/// grammar, from the analysis: the keyword and the number of each ledger line,
/// at their source columns after an escape.
#[test]
fn an_island_literal_is_coloured_by_its_grammar() {
    let n = SCRATCH_COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("vyrn_lsp_island_{}_{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("island.errors")).unwrap();
    let check = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../vyrn-cli/tests/check");
    for name in ["island.syntax", "island.errors/en.json"] {
        std::fs::copy(check.join(name), dir.join(name)).unwrap();
    }
    let src = "import { syntax } from \"std/generator/syntax\"
import * as ledger from syntax(\"./island.syntax\")

fn lines(text: ledger.LedgerText) -> Int64 {
    return ledger.parsedLedger(text).lines.length
}

fn main() -> Int64 {
    let a = lines(\"pay rent 5\")
    return a + lines(\"pay\\trent 7\")
}
";
    let path = dir.join("main.vyrn");
    std::fs::write(&path, src).unwrap();
    let uri = file_uri(&path);
    let mut client = spawn_client();
    did_open(&mut client, &uri, "vyrn", src);
    let diags = read_diags_for(&mut client, "main.vyrn");
    let none = diags.pointer("/params/diagnostics");
    assert_eq!(none, Some(&serde_json::json!([])), "{diags}");
    let toks = semantic_tokens_full(&mut client, &uri);
    let of = |line: u32, ty: &str| -> Vec<(u32, u32)> {
        (toks.iter())
            .filter(|t| t.line == line && t.ty == ty)
            .map(|t| (t.ch, t.len))
            .collect()
    };
    let line = |n: usize| src.lines().nth(n).unwrap();
    let col = |n: usize, s: &str| line(n).find(s).unwrap() as u32;
    assert_eq!(of(8, "keyword"), vec![(col(8, "pay"), 3)], "{toks:?}");
    assert_eq!(of(8, "number"), vec![(col(8, "5"), 1)], "{toks:?}");
    assert_eq!(of(9, "number"), vec![(col(9, "7"), 1)], "{toks:?}");
    let _ = client.child.kill();
    let _ = std::fs::remove_dir_all(&dir);
}

/// The pattern of `=~` is an island of `std/regex.syntax`, so the editor colours
/// it with that grammar.
#[test]
fn a_match_pattern_is_coloured_by_the_regex_grammar() {
    let n = SCRATCH_COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("vyrn_lsp_regex_{}_{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let src = "fn main() -> Int64 {
    return if \"ab\" =~ \"[a-z]{2}\" { 1 } else { 0 }
}
";
    let path = dir.join("main.vyrn");
    std::fs::write(&path, src).unwrap();
    let uri = file_uri(&path);
    let mut client = spawn_client();
    did_open(&mut client, &uri, "vyrn", src);
    let diags = read_diags_for(&mut client, "main.vyrn");
    let none = diags.pointer("/params/diagnostics");
    assert_eq!(none, Some(&serde_json::json!([])), "{diags}");
    let toks = semantic_tokens_full(&mut client, &uri);
    let inside: Vec<_> = (toks.iter())
        .filter(|t| t.line == 1 && t.ch >= 23 && t.ch < 32)
        .map(|t| (t.ch, t.len, t.ty.clone()))
        .collect();
    // A class, a count's braces and its number each have a scope of the grammar.
    let want = [
        (23, 5, "regexp"),
        (28, 1, "regexpQuantifier"),
        (29, 1, "number"),
        (30, 1, "regexpQuantifier"),
    ];
    let want: Vec<_> = (want.iter())
        .map(|&(c, l, t)| (c, l, t.to_string()))
        .collect();
    assert_eq!(inside, want, "{toks:?}");
    let _ = client.child.kill();
    let _ = std::fs::remove_dir_all(&dir);
}

/// The pattern of a refinement type is typed at each boundary of the type, and its
/// literal is one island site, so each of its tokens is sent once.
#[test]
fn a_where_pattern_is_one_island_site() {
    let n = SCRATCH_COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("vyrn_lsp_site_{}_{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let src = "type Code = String where value =~ \"[a-z]{2}\"

fn main() -> Int64 {
    let c: Code = \"ab\"
    return 0
}
";
    let path = dir.join("main.vyrn");
    std::fs::write(&path, src).unwrap();
    let uri = file_uri(&path);
    let mut client = spawn_client();
    did_open(&mut client, &uri, "vyrn", src);
    let diags = read_diags_for(&mut client, "main.vyrn");
    let none = diags.pointer("/params/diagnostics");
    assert_eq!(none, Some(&serde_json::json!([])), "{diags}");
    let toks = semantic_tokens_full(&mut client, &uri);
    let line: Vec<_> = (toks.iter())
        .filter(|t| t.line == 0 && t.ch >= 35)
        .map(|t| (t.ch, t.len, t.ty.as_str()))
        .collect();
    let want = [
        (35, 5, "regexp"),
        (40, 1, "regexpQuantifier"),
        (41, 1, "number"),
        (42, 1, "regexpQuantifier"),
    ];
    assert_eq!(line, want, "{toks:?}");
    let _ = client.child.kill();
    let _ = std::fs::remove_dir_all(&dir);
}

/// The Email pattern of a refinement type checks, and each construct of it has its
/// colour: its anchors, its lookahead and its escapes.
#[test]
fn a_where_pattern_with_a_lookahead_is_coloured() {
    let n = SCRATCH_COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("vyrn_lsp_email_{}_{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let src = r#"type Email = String where value =~ "^((?!\\.)[\\w\\-_.]*[^.])(@\\w+)(\\.\\w+(\\.\\w+)?[^.\\W])$"

fn main() -> Int64 {
    let e: Email = "a.b@x.com"
    return 0
}
"#;
    let path = dir.join("main.vyrn");
    std::fs::write(&path, src).unwrap();
    let uri = file_uri(&path);
    let mut client = spawn_client();
    did_open(&mut client, &uri, "vyrn", src);
    let diags = read_diags_for(&mut client, "main.vyrn");
    let none = diags.pointer("/params/diagnostics");
    assert_eq!(none, Some(&serde_json::json!([])), "{diags}");
    let toks = semantic_tokens_full(&mut client, &uri);
    let line: Vec<_> = (toks.iter())
        .filter(|t| t.line == 0 && t.ch >= 36)
        .map(|t| (t.ch, t.len, t.ty.as_str()))
        .collect();
    let (group, class, esc) = ("regexpGroup", "regexp", "escapeSequence");
    let (quant, look, anchor) = ("regexpQuantifier", "regexpLookaround", "regexpAnchor");
    let want = [
        (36, 1, anchor),
        (37, 1, group),
        (38, 3, look),
        (41, 3, esc),
        (44, 1, look),
        (45, 1, class),
        (46, 6, esc),
        (52, 3, class),
        (55, 1, quant),
        (56, 4, class),
        (60, 2, group),
        (63, 3, esc),
        (66, 1, quant),
        (67, 2, group),
        (69, 6, esc),
        (75, 1, quant),
        (76, 1, group),
        (77, 6, esc),
        (83, 1, quant),
        (84, 1, group),
        (85, 1, quant),
        (86, 3, class),
        (89, 3, esc),
        (92, 1, class),
        (93, 1, group),
        (94, 1, anchor),
    ];
    assert_eq!(line, want, "{toks:?}");
    let _ = client.child.kill();
    let _ = std::fs::remove_dir_all(&dir);
}

/// Every `vyrn.von` under a workspace folder is a module root: with the folder
/// one level above `dsl/`, the server asks for `dsl/*.calc` at initialize, so a
/// `.calc` file opened first is coloured and refused. A client whose
/// `semanticTokens` capability omits required fields keeps its folders. A
/// deleted manifest withdraws its globs.
#[test]
fn every_module_under_a_workspace_folder_registers_its_languages() {
    let n = SCRATCH_COUNTER.fetch_add(1, Ordering::SeqCst);
    let ws = std::env::temp_dir().join(format!("vyrn_lsp_modules_{}_{n}", std::process::id()));
    let dir = ws.join("dsl");
    let _ = std::fs::remove_dir_all(&ws);
    std::fs::create_dir_all(dir.join("calc.errors")).unwrap();
    let example = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/dsl");
    for name in [
        "vyrn.von",
        "calc.vyrn",
        "calc.syntax",
        "calc.errors/en.json",
        "calc.svg",
    ] {
        std::fs::copy(example.join(name), dir.join(name)).unwrap();
    }
    let broken = "pay rent 1200
pay power x
";
    std::fs::write(dir.join("orders.calc"), broken).unwrap();
    let mut client = LspClient::spawn().expect("spawn vyrn-lsp");
    let dynamic = serde_json::json!({ "dynamicRegistration": true });
    let caps = serde_json::json!({ "textDocument": {
        "synchronization": dynamic, "semanticTokens": dynamic
    } });
    let init_id = serde_json::json!(1);
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "id": init_id, "method": "initialize",
        "params": { "capabilities": caps, "processId": null, "workspaceFolders": [
            { "uri": file_uri(&ws), "name": "w" }
        ] }
    }));
    let _ = client.read_response(&init_id);
    client.send(&serde_json::json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }));
    let register = loop {
        let r = client.read_notification("client/registerCapability");
        if r["id"] != "vyrn/languages" {
            break r;
        }
    };
    let filter = &register["params"]["registrations"][0]["registerOptions"]["documentSelector"][0];
    assert_eq!(filter["pattern"]["pattern"], "*.calc", "{register}");
    let base = filter["pattern"]["baseUri"].as_str().unwrap();
    assert!(base.trim_end_matches('/').ends_with("/dsl"), "{base}");
    let uri = file_uri(&dir.join("orders.calc"));
    did_open(&mut client, &uri, "plaintext", broken);
    let diags = read_diags_for(&mut client, "orders.calc");
    let at = diags.pointer("/params/diagnostics/0/range/start");
    let want = serde_json::json!({ "line": 1, "character": 10 });
    assert_eq!(at, Some(&want), "{diags}");
    let id = serde_json::json!(2);
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "id": id, "method": "textDocument/semanticTokens/full",
        "params": { "textDocument": { "uri": uri } }
    }));
    let tokens = client.read_response(&id);
    let data = tokens.pointer("/result/data").and_then(|d| d.as_array());
    assert!(data.is_some_and(|d| !d.is_empty()), "{tokens}");
    std::fs::remove_file(dir.join("vyrn.von")).unwrap();
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "method": "workspace/didChangeWatchedFiles",
        "params": { "changes": [{ "uri": file_uri(&dir.join("vyrn.von")), "type": 3 }] }
    }));
    let drop = client.read_notification("client/unregisterCapability");
    let gone = drop["params"]["unregisterations"].as_array().map(Vec::len);
    assert_eq!(gone, Some(4), "{drop}");
    let _ = client.child.kill();
    let _ = std::fs::remove_dir_all(&ws);
}

/// `examples/dsl` copied to a scratch directory, with `calc.editor.vyrn` open: its text, its
/// URI and the client.
fn open_calc_editor(tag: &str) -> (String, String, LspClient) {
    open_in_dsl(tag, "calc.editor.vyrn", None)
}

/// `examples/dsl` copied to a scratch directory, with file `name` open, written as `text`
/// where it is given: its text, its URI and the client.
fn open_in_dsl(tag: &str, name: &str, text: Option<&str>) -> (String, String, LspClient) {
    let n = SCRATCH_COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("vyrn_lsp_{tag}_{}_{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("calc.errors")).unwrap();
    let example = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/dsl");
    for name in [
        "vyrn.von",
        "calc.vyrn",
        "calc.editor.vyrn",
        "calc.syntax",
        "calc.errors/en.json",
        "calc.svg",
    ] {
        std::fs::copy(example.join(name), dir.join(name)).unwrap();
    }
    if let Some(text) = text {
        std::fs::write(dir.join(name), text).unwrap();
    }
    let text = std::fs::read_to_string(dir.join(name)).unwrap();
    let uri = file_uri(&dir.join(name));
    let mut client = spawn_client();
    did_open(&mut client, &uri, "vyrn", &text);
    let _ = read_diags_for(&mut client, name);
    (text, uri, client)
}

/// A generic record of a module the file names nothing from, the `SyntaxError<Row>` a
/// generated parser refuses with, offers its fields after a dot and hovers each one.
#[test]
fn a_generic_record_of_an_unnamed_module_completes_and_hovers_its_fields() {
    let src = "import { syntax } from \"std/generator/syntax\"
import * as parsed from syntax(\"./calc.syntax\")

fn lines(text: String) -> Int64 {
    let mut n = 0
    match parsed.parseLedger(text) {
        Ok(l) => {}
        Err(errors) => {
            for e in errors {
                let r = e.row
                n = n + e.line
            }
        }
    }
    return n
}
";
    let (text, uri, mut client) = open_in_dsl("generic_field", "probe.vyrn", Some(src));
    let (line, ch) = pos_after(&text, "for e");
    let e = hover_value(&mut client, &uri, line, ch - 1).expect("a hover on `e`");
    assert!(e.contains("SyntaxError<Row>"), "{e}");
    let (line, ch) = pos_after(&text, "r = e.");
    let labels = completion_labels(&mut client, &uri, line, ch);
    for field in ["row", "line", "col", "end"] {
        assert!(labels.contains(&field.to_string()), "{field}: {labels:?}");
    }
    let row = hover_value(&mut client, &uri, line, ch + 1).expect("a hover on `row`");
    assert!(row.contains("row:"), "{row}");
    let (line, ch) = pos_after(&text, "n + e.");
    let col = hover_value(&mut client, &uri, line, ch + 1).expect("a hover on `line`");
    assert!(col.contains("line: Int64"), "{col}");
}

/// A type hint's part for a type another file declares carries the range of the type's name
/// there, and a definition asked at its start answers: an editor's click on the part asks
/// there.
#[test]
fn a_type_hint_part_of_a_foreign_type_lands_on_its_name() {
    let src = "import { syntax, SyntaxError } from \"std/generator/syntax\"
import * as parsed from syntax(\"./calc.syntax\")

fn lines(text: String) -> Int64 {
    let mut n = 0
    match parsed.parseLedger(text) {
        Ok(l) => {}
        Err(errors) => {
            for e in errors {
                n = n + e.line
            }
        }
    }
    return n
}
";
    let (_, uri, mut client) = open_in_dsl("foreign_part", "probe.vyrn", Some(src));
    let id = serde_json::json!("foreign-part");
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "id": id, "method": "textDocument/inlayHint",
        "params": {
            "textDocument": { "uri": uri },
            "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 99, "character": 0 } }
        }
    }));
    let resp = client.read_response(&id);
    let parts = (resp["result"].as_array().expect("hints").iter())
        .filter_map(|h| h["label"].as_array())
        .flatten();
    let part = (parts.into_iter())
        .find(|p| p["value"] == "SyntaxError")
        .expect("a SyntaxError part")
        .clone();
    let at = &part["location"];
    let target = at["uri"].as_str().expect("a location").to_string();
    assert!(target.ends_with("std/generator/syntax.vyrn"), "{part}");
    let path = lsp_types::Url::parse(&target)
        .unwrap()
        .to_file_path()
        .unwrap();
    let text = std::fs::read_to_string(&path).expect("std/generator/syntax.vyrn");
    let (line, from, to) = (
        at["range"]["start"]["line"].as_u64().unwrap() as usize,
        at["range"]["start"]["character"].as_u64().unwrap() as usize,
        at["range"]["end"]["character"].as_u64().unwrap() as usize,
    );
    let named = text.lines().nth(line).unwrap_or("").get(from..to);
    assert_eq!(named, Some("SyntaxError"), "{part}");
    did_open(&mut client, &target, "vyrn", &text);
    let _ = read_diags_for(&mut client, "syntax.vyrn");
    let id = serde_json::json!("foreign-def");
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "id": id, "method": "textDocument/definition",
        "params": { "textDocument": { "uri": target }, "position": at["range"]["start"] }
    }));
    let def = client.read_response(&id)["result"].clone();
    assert!(!def.is_null(), "{def}");
}

/// The definition response at the first `needle` of `text`, the cursor `skip` characters in.
fn definition_at(
    client: &mut LspClient,
    uri: &str,
    text: &str,
    needle: &str,
    skip: u32,
) -> serde_json::Value {
    let (line, col) = text
        .lines()
        .enumerate()
        .find_map(|(i, l)| l.find(needle).map(|c| (i as u32, c as u32)))
        .expect("the needle is in the text");
    let id = serde_json::json!(format!("def-{line}-{col}"));
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "id": id, "method": "textDocument/definition",
        "params": { "textDocument": { "uri": uri }, "position": { "line": line, "character": col + skip } }
    }));
    client.read_response(&id)["result"].clone()
}

/// The text `vyrn/generatedSource` answers for `uri`.
fn generated_source(client: &mut LspClient, uri: &str) -> String {
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "id": "gen-src", "method": "vyrn/generatedSource", "params": { "uri": uri }
    }));
    let resp = client.read_response(&serde_json::json!("gen-src"));
    resp["result"]
        .as_str()
        .expect("the generated text")
        .to_string()
}

/// A member of a generated namespace jumps into the generated module's read-only document,
/// at the member's declaration; the namespace's own name jumps to its first line.
#[test]
fn a_generated_namespace_member_jumps_into_its_generated_document() {
    let (text, uri, mut client) = open_calc_editor("gendef");
    let member = definition_at(&mut client, &uri, &text, "reported.reportLedger", 9);
    let target = member["uri"].as_str().expect("a location").to_string();
    let (path, query) = target.split_once('?').expect("a query");
    assert_eq!(
        path, "vyrn-gen:/syntaxReport(.calc.syntax).vyrn",
        "{member}"
    );
    assert!(query.bytes().all(|b| b.is_ascii_hexdigit()), "{query}");
    let source = generated_source(&mut client, &target);
    let line = member["range"]["start"]["line"].as_u64().unwrap() as usize;
    let declared = source.lines().nth(line).unwrap_or("");
    assert!(
        declared.contains("fn reportLedger("),
        "line {line}: {declared}"
    );
    let ns = definition_at(&mut client, &uri, &text, "as reported", 3);
    assert_eq!(ns["uri"], member["uri"], "{ns}");
    assert_eq!(ns["range"]["start"]["line"], 0, "{ns}");
}

/// A field of a generated record jumps to its name in the generated module's document, also
/// through another field, and a field of a record the document declares to its name there. A builtin field has no
/// declaration.
#[test]
fn a_declared_field_jumps_to_its_name() {
    let (text, uri, mut client) = open_calc_editor("fielddef");
    let account = definition_at(&mut client, &uri, &text, "x.account.text", 2);
    let target = account["uri"].as_str().expect("a location").to_string();
    assert!(
        target.starts_with("vyrn-gen:/syntax(.calc.syntax).vyrn?"),
        "{account}"
    );
    let source = generated_source(&mut client, &target);
    let start = &account["range"]["start"];
    let line = source.lines().nth(start["line"].as_u64().unwrap() as usize);
    let col = start["character"].as_u64().unwrap() as usize;
    assert!(
        line.unwrap_or("")[col..].starts_with("account:"),
        "{line:?}"
    );
    // A field of a field: `x.account` is typed by its declaration.
    let field = definition_at(&mut client, &uri, &text, "x.account.text", 10);
    let start = &field["range"]["start"];
    let line = source
        .lines()
        .nth(start["line"].as_u64().expect("a location") as usize);
    let col = start["character"].as_u64().unwrap() as usize;
    assert!(line.unwrap_or("")[col..].starts_with("text:"), "{line:?}");
    let token = definition_at(&mut client, &uri, &text, "x.account.text.text", 15);
    let start = &token["range"]["start"];
    let line = source
        .lines()
        .nth(start["line"].as_u64().expect("a location") as usize);
    let col = start["character"].as_u64().unwrap() as usize;
    assert!(line.unwrap_or("")[col..].starts_with("text:"), "{line:?}");
    let col = definition_at(&mut client, &uri, &text, "at.col,", 3);
    assert_eq!(col["uri"], uri, "{col}");
    let place = text
        .lines()
        .position(|l| l.starts_with("type Place"))
        .unwrap();
    assert_eq!(col["range"]["start"]["line"], place, "{col}");
    let at = text.lines().nth(place).unwrap().find("col:").unwrap();
    assert_eq!(col["range"]["start"]["character"], at, "{col}");
    let length = definition_at(&mut client, &uri, &text, "name.byteLength", 5);
    assert!(length.is_null(), "{length}");
}

/// `calc.editor.vyrn`'s client with the document of its `syntax` module open: the
/// document's text and URI.
fn open_syntax_document(client: &mut LspClient, uri: &str, text: &str) -> (String, String) {
    let account = definition_at(client, uri, text, "x.account.text", 2);
    let gen_uri = account["uri"].as_str().expect("a location").to_string();
    let gen_text = generated_source(client, &gen_uri);
    did_open(client, &gen_uri, "vyrn", &gen_text);
    (gen_text, gen_uri)
}

/// A generated module's document answers as a file does, at its own positions: a
/// definition into std and in place, a hover and a member completion.
#[test]
fn a_generated_document_answers_definition_hover_and_completion() {
    let (text, uri, mut client) = open_calc_editor("gendoc");
    let (gen, gen_uri) = open_syntax_document(&mut client, &uri, &text);
    let std = definition_at(&mut client, &gen_uri, &gen, "SyntaxError<Row>>,", 2);
    let target = std["uri"].as_str().unwrap_or("");
    assert!(target.ends_with("/std/generator/syntax.vyrn"), "{std}");
    let local = definition_at(&mut client, &gen_uri, &gen, "ruleLedger(text, p)", 2);
    assert_eq!(local["uri"], gen_uri.as_str(), "{local}");
    let decl = gen.lines().position(|l| l.starts_with("fn ruleLedger("));
    assert_eq!(local["range"]["start"]["line"], decl.unwrap(), "{local}");
    let (line, col) = pos_after(&gen, "let mut p = Parse");
    let hover = hover_value(&mut client, &gen_uri, line, col - 2).unwrap_or_default();
    assert!(hover.contains("refused: Bool"), "{hover}");
    let (line, col) = pos_after(&gen, "if !p.");
    let labels = completion_labels(&mut client, &gen_uri, line, col);
    assert!(labels.iter().any(|l| l == "refused"), "{labels:?}");
}

/// The document of `calc.editor.vyrn`'s `syntaxReport` module imports names `std/generator/syntax-report`
/// exports only to `std/generator/syntax`, its generator: they resolve, as in the load that wrote it. A
/// member of the namespace over the other generated module jumps into the document the owner
/// names that module by.
#[test]
fn a_generated_document_imports_what_its_generator_may() {
    let (text, uri, mut client) = open_calc_editor("genreport");
    let member = definition_at(&mut client, &uri, &text, "reported.reportLedger", 9);
    let gen_uri = member["uri"].as_str().expect("a location").to_string();
    let gen = generated_source(&mut client, &gen_uri);
    did_open(&mut client, &gen_uri, "vyrn", &gen);
    for (needle, skip) in [("syntaxSentence(rowParts", 2), ("SyntaxRow {", 2)] {
        let std = definition_at(&mut client, &gen_uri, &gen, needle, skip);
        let target = std["uri"].as_str().unwrap_or("");
        assert!(
            target.ends_with("/std/generator/syntax-report.vyrn"),
            "{needle}: {std}"
        );
    }
    let parse = definition_at(&mut client, &gen_uri, &gen, "parsed.parseLedger", 9);
    let account = definition_at(&mut client, &uri, &text, "x.account.text", 2);
    assert_eq!(parse["uri"], account["uri"], "{parse}");
    let (line, col) = pos_after(&gen, "rowParts(e");
    let hover = hover_value(&mut client, &gen_uri, line, col - 1).unwrap_or_default();
    assert!(hover.contains("for e: SyntaxError<Row>"), "{hover}");
    let (line, col) = pos_after(&gen, "value: h0.");
    let labels = completion_labels(&mut client, &gen_uri, line, col);
    assert!(labels.iter().any(|l| l == "copy"), "{labels:?}");
}

/// Opening a generated module's document starts no analysis of it as a file, so nothing
/// is published for it: the owner's next publish is the first.
#[test]
fn a_generated_document_publishes_no_diagnostics() {
    let (text, uri, mut client) = open_calc_editor("gendiag");
    let (_, gen_uri) = open_syntax_document(&mut client, &uri, &text);
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "method": "textDocument/didChange",
        "params": { "textDocument": { "uri": uri, "version": 2 },
                    "contentChanges": [{ "text": text }] }
    }));
    loop {
        let msg = client.read().expect("server closed before publishing");
        let at = msg.json.pointer("/params/uri").and_then(|u| u.as_str());
        if msg.json["method"] != "textDocument/publishDiagnostics" {
            continue;
        }
        assert_ne!(at, Some(gen_uri.as_str()), "{}", msg.json);
        if at.is_some_and(|u| u.ends_with("calc.editor.vyrn")) {
            break;
        }
    }
}

/// The line of the prelude document a definition at the first `needle` of `text` lands on,
/// `skip` characters in, with the line before it.
fn prelude_row(
    client: &mut LspClient,
    uri: &str,
    text: &str,
    needle: &str,
    skip: u32,
) -> (String, String) {
    let at = definition_at(client, uri, text, needle, skip);
    assert_eq!(at["uri"], "vyrn-builtin:/prelude.vyrn", "{needle}: {at}");
    let source = generated_source(client, "vyrn-builtin:/prelude.vyrn");
    let line = at["range"]["start"]["line"].as_u64().unwrap() as usize;
    let lines: Vec<&str> = source.lines().collect();
    (lines[line - 1].to_string(), lines[line].to_string())
}

/// A builtin call or method jumps to its row's declaration in the prelude document, a std
/// function, `Int64.parse` or `readFile`, to its declaration in its std file, and `Int64`
/// to its `intrinsic type` declaration, whose doc its hover shows.
#[test]
fn a_builtin_jumps_to_its_row_in_the_prelude_document() {
    let (text, uri, mut client) = open_calc_editor("builtindef");
    let at = definition_at(&mut client, &uri, &text, "parse(x.amount", 1);
    assert!(
        at["uri"]
            .as_str()
            .is_some_and(|u| u.ends_with("/std/types/int64.vyrn")),
        "{at}"
    );
    let std = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../std");
    let int64 = std::fs::read_to_string(std.join("types/int64.vyrn")).unwrap();
    let declared = int64.lines().position(|l| l.contains("fn parse(")).unwrap();
    assert_eq!(
        at["range"]["start"]["line"].as_u64(),
        Some(declared as u64),
        "{at}"
    );
    let ty = definition_at(&mut client, &uri, &text, "Int64.parse(x.amount", 1);
    let declared = (int64.lines())
        .position(|l| l == "export intrinsic type Int64")
        .unwrap();
    assert!(
        ty["uri"]
            .as_str()
            .is_some_and(|u| u.ends_with("/std/types/int64.vyrn")),
        "{ty}"
    );
    assert_eq!(
        ty["range"]["start"]["line"].as_u64(),
        Some(declared as u64),
        "{ty}"
    );
    let (line, col) = (text.lines().enumerate())
        .find_map(|(i, l)| l.find("Int64.parse(x.amount").map(|c| (i as u32, c as u32)))
        .unwrap();
    let hover = hover_value(&mut client, &uri, line, col + 1).unwrap_or_default();
    assert!(
        hover.starts_with("```vyrn\ntype Int64\n```\n\nA whole number from "),
        "{hover}"
    );
    let read = definition_at(&mut client, &uri, &text, "readFile(path)", 1);
    let fs = std::fs::read_to_string(std.join("files.vyrn")).unwrap();
    let declared = fs.lines().position(|l| l.contains("fn readFile(")).unwrap();
    assert!(
        read["uri"]
            .as_str()
            .is_some_and(|u| u.ends_with("/std/files.vyrn")),
        "{read}"
    );
    assert_eq!(
        read["range"]["start"]["line"].as_u64(),
        Some(declared as u64),
        "{read}"
    );
    let (above, copy) = prelude_row(&mut client, &uri, &text, "copy()", 1);
    assert_eq!(copy, "fn @copy", "{copy}");
    assert!(
        above.starts_with("/// A second value equal to this one."),
        "{above}"
    );
    let (_, render) = prelude_row(&mut client, &uri, &text, "toString()", 1);
    assert!(render.starts_with("fn @str<T"), "{render}");

    let syntax = std.join("generator/syntax.vyrn");
    let (text, uri) = (std::fs::read_to_string(&syntax).unwrap(), file_uri(&syntax));
    did_open(&mut client, &uri, "vyrn", &text);
    let _ = read_diags_for(&mut client, "syntax.vyrn");
    let (_, parser) = prelude_row(&mut client, &uri, &text, "syntaxParser(path)", 1);
    assert_eq!(parser, "fn syntaxParser(path: String) -> Code", "{parser}");
    let (_, reporter) = prelude_row(&mut client, &uri, &text, "syntaxReporter(path)", 1);
    assert_eq!(
        reporter, "fn syntaxReporter(path: String) -> Code",
        "{reporter}"
    );
}

/// The generator's path string jumps to the file it names.
#[test]
fn a_generator_path_jumps_to_its_file() {
    let (text, uri, mut client) = open_calc_editor("genpath");
    let link = definition_at(
        &mut client,
        &uri,
        &text,
        "syntaxReport(\"./calc.syntax\")",
        15,
    );
    let target = link[0]["targetUri"].as_str().unwrap_or("");
    assert!(target.ends_with("/calc.syntax"), "{link}");
}

/// A namespace's hover lists each member's signature.
#[test]
fn a_namespace_hover_lists_its_members_signatures() {
    let (text, uri, mut client) = open_calc_editor("genhover");
    let line = text
        .lines()
        .position(|l| l.contains("as reported"))
        .unwrap() as u32;
    let col = text
        .lines()
        .nth(line as usize)
        .unwrap()
        .find("reported")
        .unwrap() as u32;
    let v = hover_value(&mut client, &uri, line, col + 1).expect("a hover");
    assert!(v.contains("reportLedger(path: String) -> Code"), "{v}");
    assert!(!v.contains("exported member(s)"), "{v}");
}

/// A language module's companion replaces the default check: `calc.editor.vyrn`
/// refuses an account the ledger does not know, keeps the grammar's own
/// refusal, and gives an account's hover.
#[test]
fn a_language_companion_checks_past_the_grammar_and_hovers() {
    let n = SCRATCH_COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("vyrn_lsp_dslc_{}_{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("calc.errors")).unwrap();
    let example = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/dsl");
    let files = [
        "vyrn.von",
        "calc.vyrn",
        "calc.editor.vyrn",
        "calc.syntax",
        "calc.errors/en.json",
        "calc.svg",
        "orders.calc",
    ];
    for name in files {
        std::fs::copy(example.join(name), dir.join(name)).unwrap();
    }
    let uri = file_uri(&dir.join("orders.calc"));
    let mut client = spawn_client();
    let text = "pay rent 1200\npay taxes 5\npay power 85\npay power 15\n";
    did_open(&mut client, &uri, "calc", text);
    let diags = read_diags_for(&mut client, "orders.calc");
    let first = diags.pointer("/params/diagnostics/0");
    let at = first.and_then(|d| d.pointer("/range/start"));
    assert_eq!(
        at,
        Some(&serde_json::json!({ "line": 1, "character": 4 })),
        "{diags}"
    );
    let message = first
        .and_then(|d| d.pointer("/message"))
        .and_then(|m| m.as_str());
    assert_eq!(
        message,
        Some("the ledger knows no account `taxes`"),
        "{diags}"
    );
    let id = serde_json::json!(2);
    let at = serde_json::json!({ "textDocument": { "uri": uri }, "position": { "line": 2, "character": 6 } });
    client.send(&serde_json::json!({ "jsonrpc": "2.0", "id": id, "method": "textDocument/hover", "params": at }));
    let hover = client.read_response(&id).to_string();
    assert!(hover.contains("the ledger pays it 100"), "{hover}");
    let broken = "pay rent x\n";
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "method": "textDocument/didChange",
        "params": { "textDocument": { "uri": uri, "version": 2 }, "contentChanges": [{ "text": broken }] }
    }));
    let diags = read_diags_for(&mut client, "orders.calc");
    let message = diags
        .pointer("/params/diagnostics/0/message")
        .and_then(|m| m.as_str());
    assert_eq!(
        message,
        Some("a ledger line cannot hold `x` here"),
        "{diags}"
    );
    let _ = client.child.kill();
    let _ = std::fs::remove_dir_all(&dir);
}

/// A language file opened under the URI VS Code sends, with the drive letter in
/// lower case and its colon escaped, is claimed by its manifest's module as the
/// same file under `N:` is: the companion's refusal arrives at its line.
#[test]
fn a_language_file_under_the_client_spelling_of_its_drive_is_claimed() {
    let n = SCRATCH_COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("vyrn_lsp_dsld_{}_{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("calc.errors")).unwrap();
    let example = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/dsl");
    for name in [
        "vyrn.von",
        "calc.vyrn",
        "calc.editor.vyrn",
        "calc.syntax",
        "calc.errors/en.json",
        "calc.svg",
        "orders.calc",
    ] {
        std::fs::copy(example.join(name), dir.join(name)).unwrap();
    }
    let mut client = LspClient::spawn().expect("spawn vyrn-lsp");
    let init_id = serde_json::json!(1);
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "id": init_id, "method": "initialize",
        "params": { "capabilities": {}, "processId": null, "workspaceFolders": [
            { "uri": file_uri(&dir), "name": "w" }
        ] }
    }));
    let _ = client.read_response(&init_id);
    client.send(&serde_json::json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }));
    let uri = client_uri(&dir.join("orders.calc"));
    did_open(
        &mut client,
        &uri,
        "plaintext",
        "pay rent 1200\npay taxes 5\n",
    );
    let diags = read_diags_for(&mut client, "orders.calc");
    let message = diags
        .pointer("/params/diagnostics/0/message")
        .and_then(|m| m.as_str());
    let said = "the ledger knows no account `taxes`";
    assert!(
        message.is_some_and(|m| m.starts_with(said)),
        "{uri} {diags}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// A generator's report with no position shows in the root document and names its module as
/// `vyrn check` does, with no key separator; one at a place in a file sits there.
#[test]
fn a_generator_report_without_a_place_names_its_module_as_check_does() {
    let n = SCRATCH_COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("vyrn_lsp_report_{}_{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("in.txt"),
        "one
two
",
    )
    .unwrap();
    let gen = "import { report, reportHere, Warning } from \"std/generator/diagnostics\"

        export gen fn mk(path: String) -> Code {
            let w = report(Warning, path, 2, 3, \"line two is odd\")
            return w + reportHere(Warning, \"no place\") + vyrn\"export fn f() -> Int64 { return 1 }\"
        }
";
    std::fs::write(dir.join("gen.vyrn"), gen).unwrap();
    let app = "import { mk } from \"./gen\"
import { f } from mk(\"./in.txt\")

fn main() -> Int64 { return f() }
";
    std::fs::write(dir.join("app.vyrn"), app).unwrap();
    let mut client = spawn_client();
    did_open(&mut client, &file_uri(&dir.join("app.vyrn")), "vyrn", app);
    let diags = read_diags_for(&mut client, "app.vyrn");
    let all = diags["params"]["diagnostics"]
        .as_array()
        .expect("diagnostics");
    let messages: Vec<&str> = all.iter().map(|d| d["message"].as_str().unwrap()).collect();
    let [message] = messages[..] else {
        panic!("one report in the root: {diags}");
    };
    let named = "in generated by mk(\"./in.txt\") at ";
    assert!(
        message.starts_with(named) && message.ends_with("app.vyrn: no place"),
        "{message}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// `vyrn/goals` of `uri` at `(line, ch)`.
fn goals(client: &mut LspClient, uri: &str, line: u32, ch: u32) -> serde_json::Value {
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "id": 97, "method": "vyrn/goals",
        "params": { "textDocument": { "uri": uri }, "position": { "line": line, "character": ch } }
    }));
    client.read_response(&serde_json::json!(97))["result"].clone()
}

const ODD_SUM: &str = "\
import { Nat, Zero, Succ } from \"std/logic\"
fn oddSum(n: Nat) -> Nat {
    return match n {
        Zero => 0,
        Succ(k) => oddSum(k) + 2 * k + 1,
    }
}
theorem oddSumSquare(n: Nat) where oddSum(n) == n * n {
    induction n {
        Zero => simp(oddSum),
        Succ(k), ih => simp(oddSum, ih) ring,
    }
}
fn main() -> Int64 {
    return 0
}
";

/// The goals before and after a tactic are the proof's own, hypotheses as the arm names
/// them; a tactic that closes its goal leaves none.
#[test]
fn goals_at_a_tactic_are_before_and_after_it() {
    let mut client = spawn_client();
    let uri = "file:///goals/oddsum.vyrn";
    did_open(&mut client, uri, "vyrn", ODD_SUM);
    let _ = read_diags_for(&mut client, "oddsum");
    let (line, ch) = pos_after(ODD_SUM, "ih) ri");
    let g = goals(&mut client, uri, line, ch);
    assert_eq!(
        g,
        serde_json::json!({
            "before": [{ "hyps": ["k: Nat", "ih: oddSum(k) == k * k"], "target": "k * k + 2 * k + 1 == Succ(k) * Succ(k)" }],
            "after": [],
        })
    );
}

/// An arm's goal is its constructor's case, and its hover shows it.
#[test]
fn a_case_arm_shows_its_goal() {
    let mut client = spawn_client();
    let uri = "file:///goals/arm.vyrn";
    did_open(&mut client, uri, "vyrn", ODD_SUM);
    let _ = read_diags_for(&mut client, "arm");
    let (line, ch) = pos_after(ODD_SUM, "induction n {\n        Ze");
    let g = goals(&mut client, uri, line, ch);
    assert_eq!(g["after"], serde_json::Value::Null);
    assert_eq!(g["before"][0]["target"], "oddSum(Zero) == Zero * Zero");
    let hover = hover_value(&mut client, uri, line, ch).expect("a hover on the arm");
    assert!(hover.contains("|- "), "{hover}");
}

/// `vyrn/runLenses` names each block a command runs, from the parse: not one a comment
/// spells, and a test by the name `--name` takes.
#[test]
fn a_run_lens_stands_over_each_block_the_parser_reads() {
    let mut client = spawn_client();
    let uri = "file:///lenses/run.vyrn";
    let src = "// fn main() { }\nfn main() -> Int64 {\n    return 0\n}\n\n\
               test \"a \\\"b\\\"\" {\n}\n\nbench \"c\" {\n}\n";
    did_open(&mut client, uri, "vyrn", src);
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "id": 97, "method": "vyrn/runLenses",
        "params": { "textDocument": { "uri": uri } }
    }));
    assert_eq!(
        client.read_response(&serde_json::json!(97))["result"],
        serde_json::json!([
            { "line": 1, "act": "run", "name": "main" },
            { "line": 5, "act": "test", "name": "a \"b\"" },
            { "line": 8, "act": "bench", "name": "c" },
        ])
    );
}

/// `vyrn/theoremLenses` of `uri`, each as its line, title and name.
fn theorem_lenses(client: &mut LspClient, uri: &str) -> Vec<(u64, String, String)> {
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "id": 98, "method": "vyrn/theoremLenses",
        "params": { "textDocument": { "uri": uri } }
    }));
    let answer = client.read_response(&serde_json::json!(98))["result"].clone();
    let text = |v: &serde_json::Value| v.as_str().expect("a string").to_string();
    (answer.as_array().expect("a list").iter())
        .map(|l| {
            (
                l["line"].as_u64().expect("a line"),
                text(&l["title"]),
                text(&l["name"]),
            )
        })
        .collect()
}

/// Each theorem says how the check left it and what cites it, a law an impl's protocol proves
/// for it stands at the impl by name, and an edit moves the answer.
#[test]
fn a_lens_says_whether_each_theorem_is_proved() {
    let src = "\
import { Nat } from \"std/logic\"
import { LawfulEq } from \"std/logic/lawful-equality\"
type Point = { x: Int64 }
impl Eq for Point {}
impl LawfulEq for Point {}
theorem same(n: Nat) where n == n {
    rfl
}
theorem again(n: Nat) where n == n {
    apply same
}
fn main() -> Int64 {
    return 0
}
";
    let mut client = spawn_client();
    let uri = "file:///lenses/laws.vyrn";
    did_open(&mut client, uri, "vyrn", src);
    let _ = read_diags_for(&mut client, "laws");
    let at = |line, title: &str, name: &str| (line, title.to_string(), name.to_string());
    let laws = [
        at(4, "\u{2713} proved: reflexive", "Point.reflexive"),
        at(4, "\u{2713} proved: sound", "Point.sound"),
    ];
    let mut want = laws.to_vec();
    want.push(at(5, "\u{2713} proved \u{b7} cited by 1", "same"));
    want.push(at(8, "\u{2713} proved", "again"));
    assert_eq!(theorem_lenses(&mut client, uri), want);

    let broken = src.replace(
        "theorem again(n: Nat) where n == n",
        "theorem again(n: Nat) where n == 0",
    );
    let uri = "file:///lenses/broken.vyrn";
    did_open(&mut client, uri, "vyrn", &broken);
    let _ = read_diags_for(&mut client, "broken");
    want[3].1 = "\u{2717} not proved".to_string();
    assert_eq!(theorem_lenses(&mut client, uri), want);
}

/// The hover of the word that opens a tactic says what the tactic does, then its goal;
/// the rest of the tactic shows the goal alone.
#[test]
fn a_tactics_word_says_what_it_does() {
    let mut client = spawn_client();
    let uri = "file:///goals/word.vyrn";
    did_open(&mut client, uri, "vyrn", ODD_SUM);
    let _ = read_diags_for(&mut client, "word");
    let says = vyrn_frontend::tactics::row("simp").unwrap().says;
    let (line, ch) = pos_after(ODD_SUM, "Zero => si");
    let hover = hover_value(&mut client, uri, line, ch).expect("a hover on the word");
    assert!(hover.contains(says) && hover.contains("|- "), "{hover}");
    let (line, ch) = pos_after(ODD_SUM, "Zero => simp(");
    let hover = hover_value(&mut client, uri, line, ch).expect("a hover on the lemma");
    assert!(!hover.contains(says), "{hover}");
}

/// Off every tactic there are no goals.
#[test]
fn no_goals_off_a_tactic() {
    let mut client = spawn_client();
    let uri = "file:///goals/off.vyrn";
    did_open(&mut client, uri, "vyrn", ODD_SUM);
    let _ = read_diags_for(&mut client, "off");
    let (line, ch) = pos_after(ODD_SUM, "fn ma");
    assert_eq!(goals(&mut client, uri, line, ch), serde_json::Value::Null);
}

/// `textDocument/references` at the 0-based `at`: `file name:line:char` of each
/// place, sorted, or the error message.
fn references_at(
    client: &mut LspClient,
    uri: &str,
    at: (u32, u32),
    declaration: bool,
) -> Result<Vec<String>, String> {
    let id = serde_json::json!(format!("refs{}_{}_{declaration}", at.0, at.1));
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "id": id, "method": "textDocument/references",
        "params": {
            "textDocument": { "uri": uri },
            "position": { "line": at.0, "character": at.1 },
            "context": { "includeDeclaration": declaration }
        }
    }));
    let resp = client.read_response(&id);
    if let Some(msg) = resp.pointer("/error/message").and_then(|m| m.as_str()) {
        return Err(msg.to_string());
    }
    let found = resp["result"].as_array().cloned().unwrap_or_default();
    let mut out: Vec<String> = (found.iter())
        .map(|r| {
            let file = r["uri"].as_str().unwrap_or_default();
            let start = &r["range"]["start"];
            format!(
                "{}:{}:{}",
                file.rsplit('/').next().unwrap_or_default(),
                start["line"],
                start["character"]
            )
        })
        .collect();
    out.sort();
    Ok(out)
}

/// `files` in a fresh project root, under a name no other test uses.
fn project_of(files: &[(&str, &str)]) -> std::path::PathBuf {
    let n = SCRATCH_COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("vyrn_lsp_refs_{}_{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("vyrn.von"), EMPTY_PROJECT).unwrap();
    for (name, text) in files {
        std::fs::write(dir.join(name), text).unwrap();
    }
    dir
}

const REFS_SHAPES: &str = "export protocol Area {
    fn area(read self) -> Int64
}
export type Square = { export side: Int64 }
export type Circle = { export side: Int64 }
impl Area for Square {
    fn area(read self) -> Int64 { return self.side * self.side }
}
impl Area for Circle {
    fn area(read self) -> Int64 { return 3 * self.side }
}
";

const REFS_MAIN: &str = "import { Square, Circle } from \"./shapes\"
fn area(n: Int64) -> Int64 { return n }
fn main() -> Int64 {
    let all = [Square { side: 1 }]
    let c = Circle { side: 2 }
    return all[0].area() + all[0].side + c.area() + c.side + area(3)
}
";

/// A method is its protocol's member, whatever the receiver, and a field is its
/// own record's. The free function `area` and `Circle`'s `side` are other names.
#[test]
fn references_follow_a_method_and_a_field_across_files() {
    let other = "fn side() -> Int64 { return 1 }\n";
    let files = [
        ("shapes.vyrn", REFS_SHAPES),
        ("main.vyrn", REFS_MAIN),
        ("other.vyrn", other),
    ];
    let dir = project_of(&files);
    let mut client = spawn_client();
    let shapes = file_uri(&dir.join("shapes.vyrn"));
    let main = file_uri(&dir.join("main.vyrn"));
    did_open(&mut client, &shapes, "vyrn", REFS_SHAPES);
    did_open(&mut client, &main, "vyrn", REFS_MAIN);

    let method = [
        "main.vyrn:5:18",
        "main.vyrn:5:43",
        "shapes.vyrn:1:7",
        "shapes.vyrn:6:7",
        "shapes.vyrn:9:7",
    ];
    let field = [
        "main.vyrn:3:24",
        "main.vyrn:5:34",
        "shapes.vyrn:3:30",
        "shapes.vyrn:6:46",
        "shapes.vyrn:6:58",
    ];
    // The same list from the declaration, from an impl and from a call.
    for (uri, at) in [(&shapes, (1, 8)), (&shapes, (9, 8)), (&main, (5, 19))] {
        assert_eq!(
            references_at(&mut client, uri, at, true).unwrap(),
            method,
            "{at:?}"
        );
    }
    for (uri, at) in [(&shapes, (3, 31)), (&main, (5, 35)), (&main, (3, 25))] {
        assert_eq!(
            references_at(&mut client, uri, at, true).unwrap(),
            field,
            "{at:?}"
        );
    }
    let uses = references_at(&mut client, &shapes, (3, 31), false).unwrap();
    assert!(!uses.contains(&"shapes.vyrn:3:30".to_string()), "{uses:?}");
    let free = references_at(&mut client, &main, (1, 4), true).unwrap();
    assert_eq!(free, ["main.vyrn:1:3", "main.vyrn:5:61"]);

    let _ = std::fs::remove_dir_all(&dir);
    let _ = client.child.kill();
}

/// The outline names a type's own method `Square.twice`, and its source writes
/// `twice`.
#[test]
fn renaming_a_types_own_method_reaches_its_call_in_another_file() {
    let shapes = "export type Square = { export side: Int64 }\n\
impl Square { fn twice(self) -> Int64 { return self.side * 2 } }\n";
    let main = "import { Square } from \"./shapes\"\n\
fn main() -> Int64 { return Square { side: 2 }.twice() }\n";
    let dir = project_of(&[("shapes.vyrn", shapes), ("main.vyrn", main)]);
    let mut client = spawn_client();
    let uri = file_uri(&dir.join("shapes.vyrn"));
    did_open(&mut client, &uri, "vyrn", shapes);
    let (changes, err) = rename_at(&mut client, &uri, 1, 18, "double");
    assert!(err.is_none(), "{err:?}");
    assert_eq!(edits_for(&changes, "shapes.vyrn"), ["1:17=double"]);
    assert_eq!(edits_for(&changes, "main.vyrn"), ["1:47=double"]);

    let _ = std::fs::remove_dir_all(&dir);
    let _ = client.child.kill();
}

/// A clause's `old` and `decreases` are its words, so a rename of a function of that
/// name leaves them, and a cursor on one finds nothing.
#[test]
fn renaming_a_function_leaves_a_clauses_word_of_its_name() {
    let main = "fn old(n: Int64) -> Int64 { return n }
fn decreases(n: Int64) -> Int64 { return old(n) }
fn add(xs: modify Array<Int64>) -> Unit where xs.length == old(xs.length) + 1 { xs.push(old(1)) }
fn down(n: Int64 where value >= 0) -> Int64 {
    let mut k = n
    while k > 0 where k >= 0 decreases k { k = k / 2 }
    return decreases(k)
}
fn main() -> Int64 { return down(4) }
";
    let dir = project_of(&[("main.vyrn", main)]);
    let mut client = spawn_client();
    let uri = file_uri(&dir.join("main.vyrn"));
    did_open(&mut client, &uri, "vyrn", main);
    let (changes, err) = rename_at(&mut client, &uri, 0, 4, "was");
    assert!(err.is_none(), "{err:?}");
    assert_eq!(
        edits_for(&changes, "main.vyrn"),
        ["0:3=was", "1:41=was", "2:88=was"]
    );
    let (changes, err) = rename_at(&mut client, &uri, 1, 4, "falls");
    assert!(err.is_none(), "{err:?}");
    assert_eq!(
        edits_for(&changes, "main.vyrn"),
        ["1:3=falls", "6:11=falls"]
    );
    for at in [(2, 60), (5, 33)] {
        let found = references_at(&mut client, &uri, at, true).unwrap();
        assert!(found.is_empty(), "{at:?}: {found:?}");
    }

    let _ = std::fs::remove_dir_all(&dir);
    let _ = client.child.kill();
}

/// A file that names the declaration and does not load gives what it can, and a
/// warning names it. A rename refuses, because it would leave that file behind.
#[test]
fn references_warn_of_the_file_that_does_not_load() {
    let broken = "import { Square } from \"./shapes\"\nfn f( {\n";
    let dir = project_of(&[("shapes.vyrn", REFS_SHAPES), ("broken.vyrn", broken)]);
    let mut client = spawn_client();
    let shapes = file_uri(&dir.join("shapes.vyrn"));
    did_open(&mut client, &shapes, "vyrn", REFS_SHAPES);
    let (_, err) = rename_at(&mut client, &shapes, 3, 13, "Box");
    assert!(err.unwrap().contains("broken.vyrn` mentions `Square`"));

    let id = serde_json::json!("warned");
    client.send(&serde_json::json!({
        "jsonrpc": "2.0", "id": id, "method": "textDocument/references",
        "params": {
            "textDocument": { "uri": shapes },
            "position": { "line": 3, "character": 13 },
            "context": { "includeDeclaration": true }
        }
    }));
    let warned = client.read_notification("window/showMessage");
    let said = warned["params"]["message"].as_str().unwrap_or_default();
    assert!(said.contains("broken.vyrn` mentions `Square`"), "{said}");
    let found = client.read_response(&id);
    let found = found["result"].as_array().map_or(0, Vec::len);
    assert!(found >= 2, "the declaration and its impl: {found}");

    let _ = std::fs::remove_dir_all(&dir);
    let _ = client.child.kill();
}

/// A page's script and the generated client call one procedure: both are found
/// from the page, and a name the page's form supplies hides neither.
#[test]
fn references_reach_a_pages_script_and_a_generated_call() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/bin");
    let api = root.join("server/api/pastes.vyrn");
    let text = std::fs::read_to_string(&api).expect("examples/bin/server/api/pastes.vyrn");
    let uri = file_uri(&api);
    let mut client = spawn_client();
    did_open(&mut client, &uri, "vyrn", &text);
    let (l, c) = pos_after(&text, "export fn recent");
    let found = references_at(&mut client, &uri, (l, c - 1), false).unwrap();
    let page: Vec<&String> = found.iter().filter(|f| f.contains("index.vyx")).collect();
    assert_eq!(page, ["index.vyx:14:9", "index.vyx:30:28"], "{found:?}");
    let _ = client.child.kill();
}

/// A name no import brings in is offered once two letters of it are typed,
/// with the import it needs, and a refusal of it offers the same import.
#[test]
fn a_name_not_imported_yet_brings_its_import() {
    let mut client = handshake(spawn_client());
    let uri = "file:///c%3A/tmp/vyrn_import_me.vyrn";
    let src = "import { print } from \"std/io\"\n\nfn main() -> Int64 {\n    printError(\"a\")\n    return 0\n}\n";
    did_open(&mut client, uri, "vyrn", src);
    let _ = read_diags_for(&mut client, "vyrn_import_me");
    let want = "import { print, printError } from \"std/io\"";
    let applied = |edit: &serde_json::Value| {
        let at = edit["range"]["start"]["character"].as_u64().unwrap() as usize;
        let mut line = src.lines().next().unwrap().to_string();
        assert_eq!(edit["range"]["start"]["line"], 0, "{edit}");
        line.insert_str(at, edit["newText"].as_str().unwrap());
        line
    };
    let one = |items: Vec<serde_json::Value>| {
        let found = items.into_iter().filter(|i| i["label"] == "printError");
        found.collect::<Vec<_>>()
    };
    assert_eq!(one(completion_items(&mut client, uri, 3, 5)).len(), 0);
    let items = one(completion_items(&mut client, uri, 3, 7));
    assert_eq!(items.len(), 1, "{items:?}");
    assert_eq!(items[0]["labelDetails"]["description"], "std/io");
    assert_eq!(applied(&items[0]["additionalTextEdits"][0]), want);
    let actions = code_actions(&mut client, uri, 3, 6, 6);
    assert_eq!(actions.len(), 1, "{actions:?}");
    assert_eq!(actions[0]["title"], "Import `printError` from \"std/io\"");
    assert_eq!(applied(&actions[0]["edit"]["changes"][uri][0]), want);
}

/// A `.von` document is a module to the checker, so the editor explains its keys, offers them
/// and shows a wrong one at its place.
#[test]
fn a_project_file_is_checked_and_explained_by_its_type() {
    let dir = input_scratch(
        "fn main() -> Int64 { return 0 }\n",
        &[("vyrn.von", EMPTY_PROJECT)],
    );
    let uri = file_uri(&dir.join("vyrn.von"));
    let mut client = spawn_client();
    let text = "import type { Project } from \"std/project\"\n\nProject {\n    main: \"app.vyrn\",\n    format: Format { lineWidht: 120 },\n}\n";
    did_open(&mut client, &uri, "von", text);
    let diags = read_diags_for(&mut client, "vyrn.von");
    let said = &diags["params"]["diagnostics"];
    assert_eq!(said.as_array().map(Vec::len), Some(1), "{diags}");
    assert_eq!(said[0]["range"]["start"]["line"], 4, "{diags}");
    assert_eq!(said[0]["range"]["start"]["character"], 32, "{diags}");
    assert!(
        said[0]["message"].as_str().unwrap().contains("`lineWidht`"),
        "{diags}"
    );

    let text = text.replace("lineWidht", "lineWidth");
    let change = |client: &mut LspClient, version: u32, text: &str| {
        client.send(&serde_json::json!({
            "jsonrpc": "2.0", "method": "textDocument/didChange",
            "params": { "textDocument": { "uri": uri, "version": version }, "contentChanges": [{ "text": text }] }
        }));
    };
    change(&mut client, 2, &text);
    let diags = read_diags_for(&mut client, "vyrn.von");
    assert_eq!(
        diags["params"]["diagnostics"],
        serde_json::json!([]),
        "{diags}"
    );
    let mut ids = Ids::new();
    let mut ask = |client: &mut LspClient, method: &str, line: u32, character: u32| {
        let id = ids.next();
        client.send(&serde_json::json!({
            "jsonrpc": "2.0", "id": id, "method": method,
            "params": { "textDocument": { "uri": uri }, "uri": uri, "position": { "line": line, "character": character } }
        }));
        client.read_response(&id)["result"].clone()
    };
    let hover = ask(&mut client, "textDocument/hover", 4, 23).to_string();
    assert!(hover.contains("The column a line breaks at."), "{hover}");
    let labels = |offered: serde_json::Value| -> Vec<String> {
        let items = offered.as_array().cloned().unwrap_or_default();
        let label = |i: &serde_json::Value| i["label"].as_str().unwrap_or("").to_string();
        items.iter().map(label).collect()
    };
    // The keys that the record does not give yet, and the one under the cursor.
    let offered = labels(ask(&mut client, "textDocument/completion", 3, 4));
    assert!(offered.contains(&"stylesheets".to_string()), "{offered:?}");
    assert!(offered.contains(&"main".to_string()), "{offered:?}");
    assert!(!offered.contains(&"format".to_string()), "{offered:?}");
    let languages = ask(&mut client, "vyrn/languages", 0, 0);
    assert_eq!(languages["languages"], serde_json::json!([]), "{languages}");
    let text = text.replace("main: \"app.vyrn\"", "ma");
    change(&mut client, 3, &text);
    read_diags_for(&mut client, "vyrn.von");
    let half = labels(ask(&mut client, "textDocument/completion", 3, 6));
    assert!(half.contains(&"main".to_string()), "{half:?}");
    for lens in ["vyrn/runLenses", "vyrn/costLenses", "vyrn/theoremLenses"] {
        let id = serde_json::json!(format!("lens-{lens}"));
        client.send(&serde_json::json!({
            "jsonrpc": "2.0", "id": id, "method": lens, "params": { "textDocument": { "uri": uri } }
        }));
        let resp = client.read_response(&id);
        assert_eq!(resp["result"], serde_json::json!([]), "{lens}: {resp}");
    }
}
