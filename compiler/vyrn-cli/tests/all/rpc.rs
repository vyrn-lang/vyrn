//! Typed RPC: the `std/rpc` generators driven through the real
//! `vyrn` binary against the `examples/fullstack` api directory. Wire paths are derived
//! (`/_/<module>/<name>`); nothing in the tree declares a route. The tests `serve` the
//! server root and assert the wire (200, 422 with exact issue bytes, 405, 404, the
//! `$schema` registry), `emit-gen` the client stubs and dispatchers, and run the
//! in-process flavor (`examples/rpc.vyrn`) under `vyrn test`. None needs clang.
//! Generation runs with the cache disabled so a stale entry cannot mask a regression.

use crate::serving;

use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

fn repo_file(rel: &str) -> PathBuf {
    // vyrn-cli/ -> compiler/ -> repo root
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(rel)
        .canonicalize()
        .unwrap()
}

fn vyrn() -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_vyrn"));
    c.env("VYRN_NO_GEN_CACHE", "1");
    c
}

// The server runs with `--port 0` and prints the port it holds, which the harness reads
// off stderr; the harness never picks a port itself.

/// Spawns `vyrn serve examples/fullstack/server.vyrn` and waits for the startup line,
/// which names the port.
fn start_server() -> serving::Server {
    let server = repo_file("examples/fullstack/server.vyrn");
    let mut child = vyrn()
        .arg("serve")
        .arg(&server)
        .arg("--port")
        .arg("0")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn vyrn serve");
    let stdout = serving::drain(child.stdout.take().unwrap());
    let stderr = serving::drain(child.stderr.take().unwrap());
    // The accept loop is live once the banner prints. The wait is long because a
    // saturated machine starts the child slowly; a generous limit costs a green run
    // nothing.
    let port = serving::wait_for_port(&mut child, stdout, stderr, Duration::from_secs(60))
        .unwrap_or_else(|e| panic!("{e}"));
    serving::Server { child, port }
}

/// Send a raw request, read the whole `Connection: close` response, split into
/// (status_line, body).
fn request(port: u16, raw: &str) -> (String, String) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect");
    stream.write_all(raw.as_bytes()).expect("write");
    stream.flush().ok();
    let mut resp = String::new();
    stream.read_to_string(&mut resp).expect("read");
    let (head, body) = resp.split_once("\r\n\r\n").unwrap_or((resp.as_str(), ""));
    (
        head.lines().next().unwrap_or("").to_string(),
        body.to_string(),
    )
}

fn post(port: u16, path: &str, body: &str) -> (String, String) {
    request(
        port,
        &format!(
            "POST {path} HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        ),
    )
}
fn get(port: u16, path: &str) -> (String, String) {
    request(
        port,
        &format!("GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n"),
    )
}

#[test]
fn rpc_ok_encodes_the_typed_result() {
    let s = start_server();
    let (status, body) = post(s.port, "/_/users/byId", "{\"id\":7}");
    assert_eq!(status, "HTTP/1.1 200 OK");
    assert_eq!(body, "{\"id\":7,\"name\":\"user7\",\"age\":30}");
}

#[test]
fn rpc_invalid_payload_is_422_with_exact_issue_bytes() {
    let s = start_server();
    // age 200 fails `Age = Int64 where value <= 130` during decode.
    let (status, body) = post(s.port, "/_/users/create", "{\"name\":\"Bob\",\"age\":200}");
    assert_eq!(status, "HTTP/1.1 422 Unprocessable Content");
    assert_eq!(
        body,
        "{\"issues\":[{\"key\":\"validate\",\"path\":\"age\",\"message\":\"validation failed for `Age`\"}]}"
    );
}

#[test]
fn rpc_result_ok_is_200_with_tagged_ok() {
    // A `Result`-returning procedure: an application-level success is a 200
    // carrying the externally-tagged `{"Ok":true}`, never a 422.
    let s = start_server();
    let (status, body) = post(s.port, "/_/users/del", "{\"id\":5}");
    assert_eq!(status, "HTTP/1.1 200 OK");
    assert_eq!(body, "{\"Ok\":true}");
}

#[test]
fn rpc_result_err_is_200_with_tagged_err() {
    // An application-level refusal is also a 200, carrying `{"Err":".."}`: the status
    // separates transport and validation from the application outcome.
    let s = start_server();
    let (status, body) = post(s.port, "/_/users/del", "{\"id\":0}");
    assert_eq!(status, "HTTP/1.1 200 OK");
    assert_eq!(body, "{\"Err\":\"cannot delete the root user\"}");
}

#[test]
fn rpc_result_invalid_request_is_still_422() {
    // A malformed request (id is not an integer) is a decode failure: 422 with the
    // server's issues, reserved for request validation.
    let s = start_server();
    let (status, body) = post(s.port, "/_/users/del", "{\"id\":\"nope\"}");
    assert_eq!(status, "HTTP/1.1 422 Unprocessable Content");
    assert_eq!(
        body,
        "{\"issues\":[{\"key\":\"json.type\",\"path\":\"id\",\"message\":\"expected integer, found string\"}]}"
    );
}

#[test]
fn rpc_schema_registry_reflects_result_oneof() {
    let s = start_server();
    let (_status, body) = get(s.port, "/_/$schema");
    // users/del's response schema is the `Result` Ok/Err oneOf.
    assert!(
        body.contains("\"name\":\"users/del\""),
        "users/del in registry:\n{body}"
    );
    assert!(
        body.contains("\"properties\":{\"Ok\":{\"type\":\"boolean\"}}"),
        "Ok arm reflected:\n{body}"
    );
    assert!(
        body.contains("\"properties\":{\"Err\":{\"type\":\"string\"}}"),
        "Err arm reflected:\n{body}"
    );
}

#[test]
fn rpc_wrong_method_is_405() {
    let s = start_server();
    let (status, _) = get(s.port, "/_/users/byId");
    assert_eq!(status, "HTTP/1.1 405 Method Not Allowed");
}

#[test]
fn rpc_unknown_procedure_is_404() {
    let s = start_server();
    let (status, _) = post(s.port, "/_/nope", "{}");
    assert_eq!(status, "HTTP/1.1 404 Not Found");
}

#[test]
fn rpc_non_rpc_path_falls_through_to_pages() {
    let s = start_server();
    let (status, body) = get(s.port, "/");
    assert_eq!(status, "HTTP/1.1 200 OK");
    assert!(
        body.contains("vyrn fullstack"),
        "page fallback body:\n{body}"
    );
}

#[test]
fn rpc_schema_registry_lists_every_procedure() {
    let s = start_server();
    let (status, body) = get(s.port, "/_/$schema");
    assert_eq!(status, "HTTP/1.1 200 OK");
    assert!(
        body.starts_with("{\"procedures\":["),
        "registry shape:\n{body}"
    );
    assert!(
        body.contains("\"name\":\"users/byId\""),
        "users/byId in registry"
    );
    assert!(
        body.contains("\"name\":\"users/create\""),
        "users/create in registry"
    );
    // Every entry is keyed by its wire PATH as well as its name, because under a
    // derived scheme the path is what a caller has.
    assert!(
        body.contains("\"path\":\"/_/users/byId\""),
        "the derived path in the registry"
    );
    // users/byId's request carries the id property; users/create's request carries
    // a `$ref` to the validated Age (its `where` becomes a JSON Schema bound).
    assert!(
        body.contains("\"required\":[\"id\"]"),
        "users/byId request schema"
    );
    assert!(
        body.contains("\"maximum\":130"),
        "Age bound reflected into the schema"
    );
}

#[test]
fn emit_gen_client_shows_stubs_and_dispatchers() {
    let client = repo_file("examples/fullstack/client/boot.vyrn");
    let out = vyrn()
        .arg("emit-gen")
        .arg(&client)
        .output()
        .expect("emit-gen");
    assert!(
        out.status.success(),
        "emit-gen failed:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let src = String::from_utf8_lossy(&out.stdout);
    // The single shared transport, declared once.
    assert!(
        src.contains("extern fn vyrnRpcCall(proc: String, path: String, body: String) -> Int64"),
        "{src}"
    );
    // The structured-reply surface: the wire issue shape and the reply
    // union (a `Rejected` case, since the prelude `Validation` already owns `Invalid`).
    assert!(
        src.contains("export type RpcIssue = { key: String, path: String, message: String }"),
        "RpcIssue type:\n{src}"
    );
    assert!(
        src.contains("export type RpcReply<T> = "),
        "RpcReply type:\n{src}"
    );
    assert!(
        src.contains("export type Rejected = { export value: Array<RpcIssue> }"),
        "RpcReply Rejected arm:\n{src}"
    );
    assert!(
        src.contains("export fn rpcIssuesFrom(from: Array<Issue>) -> Array<RpcIssue>"),
        "issue mapper:\n{src}"
    );
    // Each stub takes (req, cb: fn(RpcReply<Ret>)) and records the callback under the
    // call id; the completion dispatcher routes the reply to it.
    assert!(
        src.contains("export fn usersById(req: GetUserReq, cb: fn(RpcReply<User>))"),
        "users/byId stub:\n{src}"
    );
    assert!(
        src.contains("let mut rpcPendingUsersById: Map<String, fn(RpcReply<User>)> = [:]"),
        "users/byId pending map:\n{src}"
    );
    assert!(
        src.contains(
            "export extern fn vyrnRpcDoneUsersById(id: Int64, status: Int64, body: String)"
        ),
        "users/byId dispatcher:\n{src}"
    );
    assert!(
        src.contains(
            "Some(cb) => rpcDeliverUsersById(key, cb.copy(), rpcUnifyUsersById(status, body))"
        ),
        "users/byId dispatch routes to the pending callback:\n{src}"
    );
    // 2xx decodes to `Done`; 422 parses issues to `Rejected`; a decode or transport
    // fault is `Failed`, carrying the locked transport wording.
    assert!(src.contains("Valid(v) => Done(v),"), "2xx -> Done:\n{src}");
    assert!(
        src.contains("Valid(bag) => Rejected(consume bag.issues),"),
        "422 -> Rejected:\n{src}"
    );
    assert!(
        src.contains("Failed(\"procedure `usersById` is unreachable\")"),
        "unreachable wording on the Failed arm:\n{src}"
    );
    // No `on<Proc>` convention is emitted.
    assert!(!src.contains("onUsersById"), "no on<Proc> emission:\n{src}");
    assert!(
        src.contains("export extern fn vyrnRpcDoneUsersCreate("),
        "users/create dispatcher"
    );
    // The contract types are re-emitted verbatim (not imported).
    assert!(
        src.contains("export type User = { id: Int64, name: Username, age: Age }"),
        "{src}"
    );
}

#[test]
fn in_process_flavor_runs_green_under_vyrn_test() {
    let example = repo_file("examples/rpc.vyrn");
    let out = vyrn()
        .arg("test")
        .arg(&example)
        .output()
        .expect("vyrn test");
    let combined =
        String::from_utf8_lossy(&out.stdout).to_string() + &String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "in-process tests failed:\n{combined}");
    assert!(
        combined.contains("3 passed, 0 failed"),
        "expected 3 green tests:\n{combined}"
    );
}
