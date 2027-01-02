//! Typed RPC: the `std/web/rpc` generators driven through the real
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
        "{\"issues\":[{\"path\":\"age\",\"rule\":\"Age\",\"values\":{\"min\":0,\"max\":130}}]}"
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
fn rpc_result_err_has_the_status_of_its_type() {
    let s = start_server();
    let (status, body) = post(s.port, "/_/users/del", "{\"id\":0}");
    assert_eq!(status, "HTTP/1.1 403 Forbidden");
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
        "{\"issues\":[{\"path\":\"id\",\"rule\":\"json.type\",\"values\":{},\"text\":\"expected integer, found string\"}]}"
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
        body.contains("\"properties\":{\"Err\":{\"$ref\":\"#/$defs/DeleteError\"}}"),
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
    // The structured-reply surface: the reply
    // union (a `Rejected` case, since the prelude `Validation` already owns `Invalid`).
    assert!(
        src.contains("export type RpcReply<T> = "),
        "RpcReply type:\n{src}"
    );
    assert!(
        src.contains("export type Rejected = { export value: Array<Issue> }"),
        "RpcReply Rejected arm:\n{src}"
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

/// What `vyrn run` prints for `app` beside the files `files`, or its report.
fn run_beside(tag: &str, files: &[(&str, &str)], app: &str) -> String {
    let dir = std::env::temp_dir().join(format!("vyrn_rpc_{tag}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for (path, body) in files.iter().chain([&("app.vyrn", app)]) {
        let path = dir.join(path);
        std::fs::create_dir_all(path.parent().expect("a folder")).expect("a folder");
        std::fs::write(path, body).expect("a file");
    }
    let out = vyrn()
        .arg("run")
        .arg(dir.join("app.vyrn"))
        .output()
        .expect("vyrn run");
    String::from_utf8_lossy(if out.status.success() {
        &out.stdout
    } else {
        &out.stderr
    })
    .replace(
        &format!("{}{}", dir.display(), std::path::MAIN_SEPARATOR),
        "",
    )
}

/// A server of an api calls no type of its own by a name that the api may use, and a
/// client says which names are its own at the type that takes one.
#[test]
fn an_api_may_name_a_type_as_the_generated_code_does() {
    let api = "export type Response = { export n: Int64 }\n\
         export type Request = { export n: Int64 }\n\
         export fn get(req: Request) -> Response {\n    return Response { n: req.n + 1 }\n}\n\
         export fn reset() {}\n";
    let app = r#"import { rpc } from "std/web/rpc"
import { connectServer } from "std/web/connect-rpc"
import { graphqlServer } from "std/web/graphql"
import { POST, http, mount } from "std/web/routes"
import { get } from http("./api/n")
import { rpcHandle } from rpc("./api")
import { connectHandle } from connectServer("./api/n")
import { graphqlHandle } from graphqlServer("./api/n")
import { Request, Response } from "std/http"
import { print } from "std/io"

fn ask(path: String) -> Request {
    return Request {
        method: "POST",
        path: path.copy(),
        query: "",
        headers: [:],
        body: bytes("{\"n\":1}"),
    }
}

fn said(r: Option<Response>) -> String {
    return match r {
        Some(a) => "\{a.status} \{a.bodyText() ?? ""}",
        None => "none",
    }
}

fn main() -> Int64 {
    print(said(rpcHandle(ask("/_/n/get"))))
    print(said(connectHandle(ask("/n.get"))))
    print(said(mount(ask("/n/get"), [[POST(get("/get"))]], [], [])))
    print(said(graphqlHandle(ask("/graphql"))))
    return 0
}
"#;
    let out = run_beside("names", &[("api/n.vyrn", api)], app);
    assert_eq!(out, "200 {\"n\":2}\n200 {\"n\":2}\n200 {\"n\":2}\n200 {\"errors\":[{\"message\":\"expected a field name in a selection set\"}]}\n");

    let failed = "export type Failed = { export n: Int64 }\nexport fn get() -> Failed {\n    return Failed { n: 1 }\n}\n";
    for form in ["client", "clientInProcess"] {
        let app = format!(
            "import {{ {form} }} from \"std/web/rpc\"\nimport {{ nGet }} from {form}(\"./api\")\n\
             fn main() -> Int64 {{ return 0 }}\n"
        );
        let out = run_beside("taken", &[("api/n.vyrn", failed)], &app);
        assert!(
            out.contains("api/n.vyrn:1:13")
                && out.contains("a client of this api exports its own `Failed`"),
            "{out}"
        );
    }
}

/// A 405 says which methods the address takes (RFC 9110, section 15.5.6).
#[test]
fn a_405_of_each_projection_names_its_method() {
    let app = r#"import { rpc } from "std/web/rpc"
import { connectServer } from "std/web/connect-rpc"
import { graphqlServer } from "std/web/graphql"
import { rpcHandle } from rpc("./api")
import { connectHandle } from connectServer("./api/n")
import { graphqlHandle } from graphqlServer("./api/n")
import { Request, Response } from "std/http"
import { print } from "std/io"

fn ask(method: String, path: String) -> Request {
    return Request { method: method.copy(), path: path.copy(), query: "", headers: [:], body: [] }
}

fn said(r: Option<Response>) {
    if let Some(a) = r {
        print("\{a.status} \{a.header("Allow") ?? "-"}")
    }
}

fn main() -> Int64 {
    said(rpcHandle(ask("GET", "/_/n/get")))
    said(rpcHandle(ask("HEAD", "/_/$schema")))
    said(rpcHandle(ask("POST", "/_/$schema")))
    said(connectHandle(ask("GET", "/n.get")))
    said(graphqlHandle(ask("GET", "/graphql")))
    return 0
}
"#;
    let api = "export type N = { export n: Int64 }\n\
         export fn get(req: N) -> N {\n    return req.copy()\n}\n";
    let out = run_beside("allow", &[("api/n.vyrn", api)], app);
    assert_eq!(out, "405 POST\n200 -\n405 GET, HEAD\n405 POST\n405 POST\n");
}

/// `connectClient` writes a module that builds, and a result without a JSON form is
/// reported at the procedure, not in the generated code.
#[test]
fn a_connect_client_builds_and_a_result_without_json_is_reported() {
    let api = "export type A = { export n: Int64 }\n\
         export fn one(req: A) -> A {\n    return req.copy()\n}\n";
    let app = r#"import { connectClient } from "std/web/connect-rpc"
import { A, one } from connectClient("./a")
import { print } from "std/io"

fn onOne(id: Int64, res: Validation<A>) {
    print(match res {
        Valid(a) => "\{id} \{a.n}",
        Invalid(issues) => "\{id} \{issues[0].path}",
    })
}

fn main() -> Int64 {
    one(A { n: 1 })
    return 0
}
"#;
    let dir = std::env::temp_dir().join(format!("vyrn_rpc_connect_{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a folder");
    std::fs::write(dir.join("a.vyrn"), api).expect("the api");
    std::fs::write(dir.join("app.vyrn"), app).expect("the app");
    let out = vyrn()
        .arg("check")
        .arg(dir.join("app.vyrn"))
        .output()
        .expect("vyrn check");
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{err}");

    let api = "export type N = { export n: fn(Int64) -> Int64 }\n\
         fn up(n: Int64) -> Int64 {\n    return n + 1\n}\n\
         export fn feed() -> N {\n    return N { n: up }\n}\n";
    let app = "import { connectServer } from \"std/web/connect-rpc\"\n\
         import { connectHandle } from connectServer(\"./a\")\n\
         fn main() -> Int64 { return 0 }\n";
    let out = run_beside("uncodable", &[("a.vyrn", api)], app);
    assert!(
        out.contains("procedure `feed` returns `N`, which cannot cross the wire"),
        "{out}"
    );
}

/// Every router sends an `Err` with the status its type gives, and the OpenAPI document
/// keeps the two sides of a `Result` apart. An error that gives none does not compile.
#[test]
fn an_error_says_which_status_its_answer_has() {
    let api = r#"import { Failing, FailureStatus } from "std/http"
export type Missing = { export id: Int64 }
export type Lent = {}
export type Why = Missing | Lent
impl Failing for Why {
    fn status(self) -> FailureStatus {
        return match self {
            Missing(_) => 404,
            Lent => 409,
        }
    }
}
export type Req = { export id: Int64 }
export type Found = Result<Req, Why>
export fn find(req: Req) -> Found {
    return match req.id {
        1 => Ok(req.copy()),
        2 => Err(Lent),
        _ => Err(Missing { id: req.id }),
    }
}
"#;
    let app = r#"import { rpc, rpcServer } from "std/web/rpc"
import { connectServer } from "std/web/connect-rpc"
import { openapi } from "std/web/openapi"
import { rpcHandle } from rpc("./api")
import { rpcHandle as oneHandle } from rpcServer("./api/n")
import { connectHandle } from connectServer("./api/n")
import { openapiJson } from openapi("./api")
import { Request, Response } from "std/http"
import { print } from "std/io"

fn ask(path: String, id: Int64) -> Request {
    return Request {
        method: "POST",
        path: path.copy(),
        query: "",
        headers: [:],
        body: bytes("{\"id\":\{id}}"),
    }
}

fn said(r: Option<Response>) {
    if let Some(a) = r {
        print("\{a.status} \{a.bodyText() ?? ""}")
    }
}

fn main() -> Int64 {
    for id in [1, 2, 3] {
        said(rpcHandle(ask("/_/n/find", id)))
        said(oneHandle(ask("/rpc/find", id)))
        said(connectHandle(ask("/n.find", id)))
    }
    let doc = openapiJson()
    print("\{doc.contains("\"default\"")} \{doc.contains("\"Err\"")}")
    return 0
}
"#;
    let out = run_beside("status", &[("api/n.vyrn", api)], app);
    assert_eq!(
        out,
        r#"200 {"Ok":{"id":1}}
200 {"Ok":{"id":1}}
200 {"Ok":{"id":1}}
409 {"Err":"Lent"}
409 {"Err":"Lent"}
409 {"code":"already_exists","message":"Lent","error":"Lent"}
404 {"Err":{"Missing":{"id":3}}}
404 {"Err":{"Missing":{"id":3}}}
404 {"code":"not_found","message":"Missing { id: 3 }","error":{"Missing":{"id":3}}}
true true
"#
    );

    let bare =
        "export type R = Result<Bool, String>\nexport fn go() -> R {\n    return Err(\"no\")\n}\n";
    let named = "export type Why = \"no\"\nexport type R = Result<Bool, Why>\nexport fn go() -> R {\n    return Err(\"no\")\n}\n";
    for (api, want) in [
        (
            bare,
            "api/x.vyrn:2:11: procedure `go` fails with `String`, which says no status",
        ),
        (named, "Why does not implement protocol `Failing`"),
    ] {
        for app in [
            "import { rpc } from \"std/web/rpc\"\nimport { rpcHandle } from rpc(\"./api\")\nfn main() -> Int64 { return 0 }\n",
            "import { connectServer } from \"std/web/connect-rpc\"\nimport { connectHandle } from connectServer(\"./api/x\")\nfn main() -> Int64 { return 0 }\n",
        ] {
            let out = run_beside("nostatus", &[("api/x.vyrn", api)], app);
            assert!(out.contains(want), "{out}");
        }
    }
}

/// A setting that `rpc` would ignore is reported at the `rpc.json` that has it.
#[test]
fn a_broken_rpc_json_is_reported() {
    let api = "export type N = { export n: Int64 }\n\
         export fn pay(req: N) -> N {\n    return req.copy()\n}\n";
    for (config, want) in [
        ("{\"prefix\": \"/api\",}", "line 1"),
        ("{\"prefx\": \"/api\"}", "`prefx` is no setting"),
        (
            "{\"pin\": {\"acct/pya\": \"/pay\"}}",
            "`acct/pya`, and no such procedure",
        ),
    ] {
        for form in ["rpc", "client"] {
            let name = if form == "rpc" {
                "rpcHandle"
            } else {
                "acctPay"
            };
            let app = format!(
                "import {{ {form} }} from \"std/web/rpc\"\nimport {{ {name} }} from {form}(\"./api\")\n\
                 fn main() -> Int64 {{ return 0 }}\n"
            );
            let files = [("api/acct.vyrn", api), ("api/rpc.json", config)];
            let out = run_beside("config", &files, &app);
            assert!(out.contains("rpc.json:1:1") && out.contains(want), "{out}");
        }
    }
}
