//! The contract-export generators (`std/web/connect-rpc`, `std/web/openapi`,
//! `std/web/graphql`), run through the `vyrn` binary over a fixture contract.
//!
//! The generator cache is disabled so a stale entry never masks a regression.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use crate::serving;

use vyrn_frontend::schema::{parse_json, Json};

/// The parser preserves insertion order.
fn obj_keys(j: &Json) -> Vec<String> {
    match j {
        Json::Obj(fields) => fields.iter().map(|(k, _)| k.clone()).collect(),
        other => panic!("expected a JSON object, got {other:?}"),
    }
}

fn vyrn() -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_vyrn"));
    c.env("VYRN_NO_GEN_CACHE", "1");
    c
}

static COUNTER: AtomicUsize = AtomicUsize::new(0);

/// A fresh directory holding the fixture contract and the four generator roots.
fn fixture() -> PathBuf {
    let n = COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("vyrn_exports_{}_{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    write(&dir.join("wire.vyrn"), WIRE);
    write(&dir.join("contract.vyrn"), CONTRACT);
    write(&dir.join("connect_server.vyrn"), CONNECT_SERVER_ROOT);
    write(&dir.join("connect_client.vyrn"), CONNECT_CLIENT_ROOT);
    write(&dir.join("oa.vyrn"), OA_ROOT);
    write(&dir.join("gql.vyrn"), GQL_ROOT);
    dir
}

fn write(path: &Path, body: &str) {
    std::fs::write(path, body).unwrap();
}

fn emit_gen(root: &Path) -> String {
    let out = vyrn().arg("emit-gen").arg(root).output().expect("emit-gen");
    assert!(
        out.status.success(),
        "emit-gen failed:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).to_string()
}

fn run(root: &Path) -> String {
    let out = vyrn().arg("run").arg(root).output().expect("run");
    assert!(
        out.status.success(),
        "run failed:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).to_string()
}

const WIRE: &str = r#"import { Failing, FailureStatus } from "std/http"
/// A user id (positive).
export type UserId = Int64 where value >= 1
/// A bounded display name.
export type UserName = String where value.byteLength >= 1 && value.byteLength <= 40
export type Circle = { export value: Int64 }
export type Rect = { export first: Int64, export second: Int64 }
export type Dot = {}
/// A shape with full and empty cases.
export type Shape = Circle | Rect | Dot
export type Red = {}
export type Green = {}
export type Blue = {}
/// A colour of empty cases.
export type Colour = Red | Green | Blue
/// A stored user.
export type User = { id: UserId, name: UserName, colour: Colour }
/// A create request.
export type CreateReq = { name: UserName }
export type UserError = "nope"
impl Failing for UserError {
    fn status(self) -> FailureStatus {
        return 404
    }
}
/// An application outcome.
export type UserResult = Result<User, UserError>
/// Name -> count.
export type Tally = Map<String, Int64>
"#;

const CONTRACT: &str = r#"import { UserId, UserName, User, CreateReq, UserResult, Tally, Shape, Dot } from "./wire"
/// A fetch-by-id request.
export type IdReq = { id: UserId }
/// Fetch a user by id.
export fn getUser(req: IdReq) -> UserResult {
    return Err("nope")
}
/// Create a user.
export mut fn createUser(req: CreateReq) -> UserResult {
    return Err("nope")
}
/// The whole tally.
export fn listTally() -> Tally {
    let m: Map<String, Int64> = [:]
    return m
}
/// Echo the canonical shape. Deliberately without a `get`/`list` prefix: the
/// kind comes from `mut`, never from the name.
export fn shape() -> Shape {
    return Dot
}
"#;

const CONNECT_SERVER_ROOT: &str = r#"import { connectServer } from "std/web/connect-rpc"
import { connectHandle } from connectServer("./contract")
fn main() -> Int64 {
    return 0
}
"#;

const CONNECT_CLIENT_ROOT: &str = r#"import { connectClient } from "std/web/connect-rpc"
import { getUser } from connectClient("./contract")
fn main() -> Int64 {
    return 0
}
"#;

const OA_ROOT: &str = r#"import { openapi } from "std/web/openapi"
import { openapiJson } from openapi("./contract")
fn main() -> Int64 {
    print(openapiJson())
    return 0
}
import { print } from "std/io"
"#;

const GQL_ROOT: &str = r#"import { sdl } from "std/web/graphql"
import { sdlText } from sdl("./contract")
fn main() -> Int64 {
    print(sdlText())
    return 0
}
import { print } from "std/io"
"#;

#[test]
fn emit_gen_connect_server_shows_the_router_and_dispatchers() {
    let dir = fixture();
    let src = emit_gen(&dir.join("connect_server.vyrn"));
    assert!(
        src.contains("import { getUser, createUser, listTally, shape"),
        "procedures imported:\n{src}"
    );
    assert!(
        src.contains("} from \"./contract\""),
        "contract import:\n{src}"
    );
    assert!(
        src.contains("from \"./wire\""),
        "wire types imported:\n{src}"
    );
    assert!(
        src.contains(
            "type ConnectError = { code: String, message: String, details: Array<Issue> }"
        ),
        "{src}"
    );
    assert!(
        src.contains("code: \"invalid_argument\""),
        "invalid_argument builder:\n{src}"
    );
    assert!(
        src.contains("\\\"unimplemented\\\"") || src.contains("\"unimplemented\""),
        "unimplemented:\n{src}"
    );
    assert!(
        src.contains("fn connectDispatchGetUser(body: String) -> ConnectHttpResponse"),
        "{src}"
    );
    assert!(
        src.contains("Valid(input) => connectAnswerGetUser(getUser(input))"),
        "{src}"
    );
    assert!(
        src.contains("Invalid(issues) => connectFail400(issues)"),
        "{src}"
    );
    assert!(
        src.contains(
            "export fn connectHandle(req: ConnectHttpRequest) -> Option<ConnectHttpResponse>"
        ),
        "{src}"
    );
    assert!(
        src.contains("if req.path == \"/contract.getUser\""),
        "{src}"
    );
    // A known procedure with a non-POST method is a 405, not the 501 of an
    // unknown procedure.
    assert!(src.contains("if req.method != \"POST\""), "{src}");
    assert!(
        src.contains("Response.text(405, \"text/plain\", \"method not allowed\")"),
        "{src}"
    );
    assert!(
        src.contains("if req.path.startsWith(\"/contract.\")"),
        "unknown-proc prefix:\n{src}"
    );
    assert!(
        src.contains("fn connectDispatchListTally(body: String) -> ConnectHttpResponse"),
        "{src}"
    );
}

#[test]
fn emit_gen_connect_client_shows_stubs_dispatchers_and_unify() {
    let dir = fixture();
    let src = emit_gen(&dir.join("connect_client.vyrn"));
    // The client links no server body, so the types are re-emitted.
    assert!(
        src.contains("export type UserResult = Result<User, UserError>"),
        "{src}"
    );
    assert!(
        src.contains("extern fn vyrnConnectCall(path: String, body: String) -> Int64"),
        "{src}"
    );
    assert!(src.contains("export fn getUser(req: IdReq) {"), "{src}");
    assert!(
        src.contains("vyrnConnectCall(\"/contract.getUser\", toJson(req))"),
        "{src}"
    );
    assert!(
        src.contains("export extern fn connectDoneGetUser(id: Int64, status: Int64, body: String)"),
        "{src}"
    );
    assert!(
        src.contains("if status == 200 { return fromJson<UserResult>(body) }"),
        "{src}"
    );
    assert!(
        src.contains("Valid(err) => Invalid(consume err.details)"),
        "{src}"
    );
    assert!(src.contains("procedure `getUser` is unreachable"), "{src}");
}

#[test]
fn openapi_document_is_wellformed_and_deterministic() {
    let dir = fixture();
    let doc = run(&dir.join("oa.vyrn"));
    let doc = doc.trim_end();
    let again = run(&dir.join("oa.vyrn"));
    assert_eq!(
        doc,
        again.trim_end(),
        "OpenAPI generation must be byte-stable"
    );

    let v = parse_json(doc).expect("OpenAPI must parse as JSON");
    assert_eq!(v.get("openapi").and_then(|j| j.as_str()), Some("3.1.0"));
    assert!(
        v.get("info")
            .and_then(|i| i.get("title"))
            .and_then(|t| t.as_str())
            .is_some(),
        "info.title"
    );
    assert!(
        v.get("info")
            .and_then(|i| i.get("version"))
            .and_then(|t| t.as_str())
            .is_some(),
        "info.version"
    );
    // In declaration order.
    let paths = v.get("paths").expect("paths");
    assert_eq!(
        obj_keys(paths),
        vec![
            "/rpc/getUser",
            "/rpc/createUser",
            "/rpc/listTally",
            "/rpc/shape"
        ]
    );
    let op = paths
        .get("/rpc/getUser")
        .and_then(|p| p.get("post"))
        .expect("getUser.post");
    let ref_of = |op: &Json, code: &str| -> String {
        op.get("responses")
            .and_then(|r| r.get(code))
            .and_then(|c| c.get("content"))
            .and_then(|c| c.get("application/json"))
            .and_then(|c| c.get("schema"))
            .and_then(|s| s.get("$ref"))
            .and_then(|r| r.as_str())
            .unwrap_or("")
            .to_string()
    };
    let req_ref = op
        .get("requestBody")
        .and_then(|b| b.get("content"))
        .and_then(|c| c.get("application/json"))
        .and_then(|c| c.get("schema"))
        .and_then(|s| s.get("$ref"))
        .and_then(|r| r.as_str());
    assert_eq!(req_ref, Some("#/components/schemas/IdReq"));
    assert_eq!(ref_of(op, "422"), "#/components/schemas/RpcIssues");
    let schemas = v
        .get("components")
        .and_then(|c| c.get("schemas"))
        .expect("schemas");
    let names = obj_keys(schemas);
    let mut sorted = names.clone();
    sorted.sort();
    assert_eq!(names, sorted, "components/schemas keys must be sorted");
    for want in [
        "UserId",
        "UserName",
        "User",
        "UserError",
        "UserResult",
        "Tally",
        "Shape",
        "Colour",
        "IdReq",
    ] {
        assert!(
            names.iter().any(|n| n == want),
            "missing schema {want}: {names:?}"
        );
    }
    assert_eq!(
        schemas.get("UserId").and_then(|s| s.get("minimum")),
        Some(&Json::Num(1.0))
    );
    assert!(
        matches!(
            schemas.get("UserResult").and_then(|s| s.get("oneOf")),
            Some(Json::Arr(_))
        ),
        "Result -> oneOf"
    );
    assert!(
        schemas
            .get("Tally")
            .and_then(|s| s.get("additionalProperties"))
            .is_some(),
        "Map -> additionalProperties"
    );
    // Each component is `$id`-scoped so its `$defs` refs resolve.
    assert_eq!(
        schemas
            .get("User")
            .and_then(|s| s.get("$id"))
            .and_then(|i| i.as_str()),
        Some("User")
    );
}

/// Each path of the document reaches a procedure of the router beside it: of an api
/// directory with a path rule and a pin of its own, and of one module.
#[test]
fn the_openapi_document_names_the_paths_that_are_served() {
    let dir = fixture();
    let api = dir.join("api/shop");
    std::fs::create_dir_all(&api).unwrap();
    let procedure = "export type Ask = { n: Int64 }\n\
                     export fn twice(a: Ask) -> Ask {\n    return Ask { n: a.n * 2 }\n}\n\
                     export fn all() -> Ask {\n    return Ask { n: 1 }\n}\n";
    write(&dir.join("api/plain.vyrn"), procedure);
    write(&api.join("orders.vyrn"), "export mut fn wipe() {}\n");
    write(
        &dir.join("api/rpc.json"),
        r#"{ "prefix": "/rpc2", "path": "v1/{module}.{name}", "pin": { "plain/all": "/all" } }"#,
    );
    let asked = |server: &str, source: &str| {
        let root = dir.join("ask.vyrn");
        let src = r#"import { Request } from "std/http"
import { print } from "std/io"
import { JObj } from "std/json"
import { fieldAt, fieldsOf } from "std/json/decoder"
import { parseJson } from "std/json/reader"
import { openapi } from "std/web/openapi"
import { SERVER } from "std/web/rpc"
import { openapiJson } from openapi("SOURCE")
import { rpcHandle } from SERVER("SOURCE")

fn main() -> Int64 {
    let Ok(doc) = parseJson(openapiJson()) else { return 1 }
    for p in fieldsOf(fieldAt(fieldsOf(doc), "paths")) {
        let req = Request { method: "POST", path: p.key.copy(), query: "", headers: [:], body: bytes("{}") }
        let status = match rpcHandle(req) {
            Some(r) => r.status,
            None => 404,
        }
        print("\{p.key} \{status}")
    }
    return 0
}
"#;
        write(
            &root,
            &src.replace("SERVER", server).replace("SOURCE", source),
        );
        run(&root)
    };
    assert_eq!(
        asked("rpc", "./api"),
        "/rpc2/v1/plain.twice 422\n/all 200\n/rpc2/v1/shop/orders.wipe 204\n"
    );
    assert_eq!(
        asked("rpcServer", "./contract"),
        "/rpc/getUser 422\n/rpc/createUser 422\n/rpc/listTally 200\n/rpc/shape 200\n"
    );
}

/// The examples publish a document of the procedures they mount.
#[test]
fn the_examples_serve_each_path_of_their_openapi_document() {
    for example in ["shelf", "bin"] {
        let root = repo_file(&format!("examples/{example}/server.vyrn"));
        let mut child = vyrn()
            .args(["serve", "--port", "0"])
            .arg(&root)
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .expect("serve");
        let out = serving::drain(child.stdout.take().unwrap());
        let err = serving::drain(child.stderr.take().unwrap());
        let port = serving::wait_for_port(&mut child, out, err, Duration::from_secs(180))
            .unwrap_or_else(|e| panic!("{e}"));
        let server = serving::Server { child, port };
        let ask = |method: &str, path: &str| {
            let mut s = TcpStream::connect(("127.0.0.1", server.port)).expect("connect");
            write!(
                s,
                "{method} {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n"
            )
            .expect("ask");
            let mut answer = String::new();
            s.read_to_string(&mut answer).expect("read the answer");
            answer
        };
        let answer = ask("GET", "/openapi.json");
        let (_, doc) = answer.split_once("\r\n\r\n").expect("a head and a body");
        let doc = parse_json(doc).expect("the document is JSON");
        let paths = obj_keys(doc.get("paths").expect("paths"));
        assert!(paths.len() > 2, "{example}: {paths:?}");
        for path in paths {
            let answer = ask("POST", &path);
            let status = answer.split(' ').nth(1).unwrap_or("");
            assert!(
                ["200", "422"].contains(&status),
                "{example}, {path}: {answer}"
            );
        }
    }
}

#[test]
fn graphql_sdl_is_wellformed_and_deterministic() {
    let dir = fixture();
    let sdl = run(&dir.join("gql.vyrn"));
    let again = run(&dir.join("gql.vyrn"));
    assert_eq!(sdl, again, "SDL generation must be byte-stable");

    sdl_grammar_sane(&sdl);
    sdl_block_strings_wellformed(&sdl);
    sdl_definitions_are_valid(&sdl);

    assert!(sdl.contains("type User {"), "object type:\n{sdl}");
    assert!(sdl.contains("input UserInput {"), "input twin:\n{sdl}");
    assert!(sdl.contains("scalar UserId"), "validated scalar:\n{sdl}");
    assert!(sdl.contains("value >= 1"), "constraint documented:\n{sdl}");
    assert!(sdl.contains("id: UserId!"), "non-null field:\n{sdl}");
    assert!(
        sdl.contains("enum Colour {"),
        "union of empty records:\n{sdl}"
    );
    assert!(sdl.contains("type Shape {"), "union -> tagged type:\n{sdl}");
    assert!(
        sdl.contains("Circle: Circle") && sdl.contains("Rect: Rect"),
        "a case is its record:\n{sdl}"
    );
    assert!(sdl.contains("Dot: Boolean"), "empty case marker:\n{sdl}");
    assert!(
        sdl.contains("type UserResult {")
            && sdl.contains("Ok: User")
            && sdl.contains("Err: UserError"),
        "Result -> tagged:\n{sdl}"
    );
    assert!(sdl.contains("scalar JSON"), "JSON scalar:\n{sdl}");
    assert!(
        sdl.contains("scalar Tally"),
        "named map alias -> scalar:\n{sdl}"
    );
    // A `mut fn` is a Mutation, everything else a Query. `shape` has
    // no `get`/`list` prefix.
    let q = sdl
        .split("type Query {")
        .nth(1)
        .unwrap()
        .split('}')
        .next()
        .unwrap();
    assert!(
        q.contains("getUser(input: IdReqInput!): UserResult"),
        "getUser in Query:\n{q}"
    );
    assert!(q.contains("listTally: Tally"), "listTally in Query:\n{q}");
    assert!(
        q.contains("shape: Shape"),
        "unprefixed accessor in Query:\n{q}"
    );
    let m = sdl
        .split("type Mutation {")
        .nth(1)
        .unwrap()
        .split('}')
        .next()
        .unwrap();
    assert!(
        m.contains("createUser(input: CreateReqInput!): UserResult"),
        "createUser in Mutation:\n{m}"
    );
    assert_eq!(
        m.lines().filter(|l| !l.trim().is_empty()).count(),
        1,
        "only the `mut fn` is a Mutation:\n{m}"
    );
    assert!(
        sdl.contains("\"\"\"A stored user.\"\"\""),
        "type doc -> description:\n{sdl}"
    );
}

/// A `"` in a predicate and a `"""` in a doc must not break the description or
/// split a field; unescaped, they produced invalid SDL.
#[test]
fn graphql_sdl_escapes_descriptions_and_splits_string_aware() {
    let n = COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("vyrn_gql_torture_{}_{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    // A trailing quote in the regex (the shelf `Url` shape), and a predicate
    // holding a comma, a brace and an escaped quote.
    write(
        &dir.join("wire.vyrn"),
        r#"/// A URL: must look like http(s)://…
export type Url = String where value =~ "https?://.+"
/// A weird scalar with a comma, a brace } and a quote in the predicate.
export type Weird = String where value =~ "a,b}c\"d"
/// A record referencing both validated scalars.
export type Rec = { url: Url, weird: Weird }
export type IdReq = { id: Int64 }
"#,
    );
    write(
        &dir.join("contract.vyrn"),
        r#"import { Rec, Url, Weird, IdReq } from "./wire"
/// Fetch a record.
export fn getRec(req: IdReq) -> Rec {
    return Rec { url: "http://x", weird: "y" }
}
"#,
    );
    write(&dir.join("gql.vyrn"), GQL_ROOT);
    let sdl = run(&dir.join("gql.vyrn"));

    sdl_block_strings_wellformed(&sdl);
    // The predicate's comma must not fabricate a field.
    let rec = sdl
        .split("type Rec {")
        .nth(1)
        .unwrap()
        .split('}')
        .next()
        .unwrap();
    assert!(rec.contains("url: Url!"), "url field:\n{rec}");
    assert!(rec.contains("weird: Weird!"), "weird field:\n{rec}");
    assert_eq!(rec.matches(':').count(), 2, "exactly two fields:\n{rec}");
    assert!(sdl.contains("\"\"\"\nA URL: must look like http(s)://… — String where value =~ \"https?://.+\"\n\"\"\""),
        "padded Url description:\n{sdl}");
}

/// GraphQL block strings define one escape, `\"""`, so a doc ending in a
/// backslash turns the closing delimiter into it and swallows every definition
/// after it (`graphql-js`: "Unexpected description").
#[test]
fn graphql_sdl_descriptions_close_around_a_trailing_backslash() {
    // One type, so nothing after its description closes a runaway block string.
    let dir = gql_fixture(
        "/// Ends with a backslash \\\n\
         export type Thing = { name: String }\n\
         export fn getThing() -> Thing { return Thing { name: \"x\" } }\n",
    );
    let sdl = run(&dir.join("gql.vyrn"));
    sdl_definitions_are_valid(&sdl);
    sdl_block_strings_wellformed(&sdl);

    // A later description's opener would close the runaway one and hide it, so
    // definitions are looked for in the body a lexer sees.
    let dir = gql_fixture(
        "/// Ends with a backslash \\\n\
         export type Slash = { name: String }\n\
         /// \\\n\
         export type Lone = { a: Int64 }\n\
         /// Holds a \"\"\" triple quote inside\n\
         export type Triple = { b: Int64 }\n\
         /// Holds a literal \\\"\"\" escape inside\n\
         export type Escaped = { c: Int64 }\n\
         export type Plain = { d: Int64 }\n\
         export fn getSlash() -> Slash { return Slash { name: \"x\" } }\n\
         export fn getLone() -> Lone { return Lone { a: 1 } }\n\
         export fn getTriple() -> Triple { return Triple { b: 1 } }\n\
         export fn getEscaped() -> Escaped { return Escaped { c: 1 } }\n\
         export fn getPlain() -> Plain { return Plain { d: 1 } }\n",
    );
    let sdl = run(&dir.join("gql.vyrn"));
    // Definitions after each description must still be definitions.
    sdl_block_strings_wellformed(&sdl);
    sdl_definitions_are_valid(&sdl);
    let body = sdl_without_descriptions(&sdl);
    for name in [
        "type Slash {",
        "type Lone {",
        "type Triple {",
        "type Escaped {",
        "type Plain {",
    ] {
        assert!(
            body.contains(name),
            "{name} was swallowed into a description:\n{sdl}"
        );
    }
    // The newline keeps a trailing backslash away from the delimiter.
    assert!(
        sdl.contains("\"\"\"\nEnds with a backslash \\\n\"\"\""),
        "trailing backslash not padded:\n{sdl}"
    );
    assert!(sdl.contains("\"\"\"\n\\\n\"\"\""), "lone backslash:\n{sdl}");
    // A body that already holds `\"""` emits `\\"""`, so it round-trips.
    assert!(
        sdl.contains("\"\"\"Holds a \\\"\"\" triple quote inside\"\"\""),
        "embedded triple quote:\n{sdl}"
    );
    assert!(
        sdl.contains("\"\"\"Holds a literal \\\\\"\"\" escape inside\"\"\""),
        "literal escape sequence:\n{sdl}"
    );
    assert!(
        sdl.contains("type Plain {") && !sdl.contains("\"\"\"\"\"\""),
        "an absent doc emitted an empty description:\n{sdl}"
    );
}

/// Lexes the document as GraphQL would, with `"""..."""` descriptions opaque and
/// `\"""` the sole escape. Asserts every string terminates and brackets
/// balance outside strings and `#` comments.
fn sdl_block_strings_wellformed(sdl: &str) {
    let b = sdl.as_bytes();
    let n = b.len();
    let (mut i, mut depth, mut paren, mut brack) = (0usize, 0i32, 0i32, 0i32);
    let is_tq = |j: usize| j + 2 < n && b[j] == b'"' && b[j + 1] == b'"' && b[j + 2] == b'"';
    while i < n {
        if b[i] == b'#' {
            while i < n && b[i] != b'\n' {
                i += 1;
            }
        } else if is_tq(i) {
            i += 3;
            loop {
                assert!(i < n, "unterminated block string in SDL:\n{sdl}");
                if b[i] == b'\\'
                    && i + 3 < n
                    && b[i + 1] == b'"'
                    && b[i + 2] == b'"'
                    && b[i + 3] == b'"'
                {
                    i += 4; // an escaped `\"""`
                } else if is_tq(i) {
                    i += 3;
                    break;
                } else {
                    i += 1;
                }
            }
        } else if b[i] == b'"' {
            // A bare quote outside a block string: a `""""` boundary lands here.
            i += 1;
            while i < n && b[i] != b'"' {
                i += if b[i] == b'\\' { 2 } else { 1 };
            }
            assert!(
                i < n,
                "stray quote / quadruple-quote boundary in SDL:\n{sdl}"
            );
            i += 1;
        } else {
            match b[i] {
                b'{' => depth += 1,
                b'}' => {
                    depth -= 1;
                    assert!(depth >= 0, "unbalanced }} in SDL:\n{sdl}");
                }
                b'(' => paren += 1,
                b')' => paren -= 1,
                b'[' => brack += 1,
                b']' => brack -= 1,
                _ => {}
            }
            i += 1;
        }
    }
    assert_eq!(depth, 0, "unbalanced braces in SDL:\n{sdl}");
    assert_eq!(paren, 0, "unbalanced parens in SDL:\n{sdl}");
    assert_eq!(brack, 0, "unbalanced brackets in SDL:\n{sdl}");
}

/// Checks brackets balance, each `{` opens a `type|input|enum <Name> {` header,
/// and a `scalar` line has two tokens.
fn sdl_grammar_sane(sdl: &str) {
    let mut depth: i32 = 0;
    let (mut paren, mut brack) = (0i32, 0i32);
    for c in sdl.chars() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                assert!(depth >= 0, "unbalanced }} in SDL");
            }
            '(' => paren += 1,
            ')' => paren -= 1,
            '[' => brack += 1,
            ']' => brack -= 1,
            _ => {}
        }
    }
    assert_eq!(depth, 0, "unbalanced braces in SDL");
    assert_eq!(paren, 0, "unbalanced parens in SDL");
    assert_eq!(brack, 0, "unbalanced brackets in SDL");

    for line in sdl.lines() {
        let t = line.trim();
        if t.ends_with('{') {
            let head: Vec<&str> = t.trim_end_matches('{').trim().split_whitespace().collect();
            assert!(
                matches!(head.as_slice(), [kw, _name] if ["type", "input", "enum"].contains(kw)),
                "block opener is not a `type|input|enum Name {{` header: {t:?}"
            );
        }
        if t.starts_with("scalar ") {
            assert_eq!(t.split_whitespace().count(), 2, "scalar line shape: {t:?}");
        }
    }
}

/// The path of a repo-relative file, in the loader-parseable spelling.
fn repo_file(rel: &str) -> PathBuf {
    let p = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(rel)
        .canonicalize()
        .unwrap();
    let s = p.to_string_lossy().replace('\\', "/");
    PathBuf::from(s.strip_prefix("//?/").unwrap_or(&s).to_string())
}

/// Asserts `vyrn test <file>` is green and ran at least `least` blocks, so a
/// suite that stops being discovered fails.
fn assert_suite_green(rel: &str, least: usize) {
    let out = vyrn()
        .arg("test")
        .arg(repo_file(rel))
        .output()
        .expect("vyrn test");
    let combined =
        String::from_utf8_lossy(&out.stdout).to_string() + &String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{rel} unit tests failed:\n{combined}");
    assert!(combined.contains("0 failed"), "{rel}:\n{combined}");
    let ran: usize = combined
        .split(" passed")
        .next()
        .and_then(|s| s.rsplit(|c: char| !c.is_ascii_digit()).next())
        .and_then(|n| n.parse().ok())
        .unwrap_or(0);
    assert!(
        ran >= least,
        "{rel}: expected at least {least} tests, ran {ran}:\n{combined}"
    );
}

/// The parity harness runs this example's `main` but never its `test` blocks.
#[test]
fn graphql_example_unit_tests_run_green() {
    assert_suite_green("examples/graphql.vyrn", 10);
}

/// A union answers the fields of its record whether JSON names the record around it or a
/// field tells the records apart, by a word, a number or a named literal.
#[test]
fn a_graphql_union_answers_the_record_it_holds() {
    let dir = gql_fixture(
        r#"export type Card = { kind: "card", last4: String }
export type Cash = { kind: "cash", amount: Int64 }
export type Pay = Card | Cash
export type Second = 2
export type One = { version: 1, old: String }
export type Two = { version: Second, next: Pay }
export type Record = One | Two
export type Circle = { radius: Int64 }
export type Square = { side: Int64 }
export type Shape = Circle | Square
export type Dot = {}
export type Mark = Circle | Dot
export type Order = { pay: Pay, parts: Array<Pay>, record: Record, shape: Shape, marks: Array<Mark> }
export fn order() -> Order {
    return Order {
        pay: Card { kind: "card", last4: "4242" },
        parts: [Cash { kind: "cash", amount: 7 }, Card { kind: "card", last4: "1" }],
        record: Two { version: 2, next: Cash { kind: "cash", amount: 8 } },
        shape: Circle { radius: 3 },
        marks: [Dot {}, Circle { radius: 4 }],
    }
}
"#,
    );
    write(
        &dir.join("ask.vyrn"),
        r#"import { Request } from "std/http"
import { print } from "std/io"
import { graphqlServer } from "std/web/graphql"
import { graphqlHandle } from graphqlServer("./contract")

fn main() -> Int64 {
    let parts = "parts { Card { kind } Cash { amount } }"
    let record = "record { One { old } Two { next { Cash { amount } } } }"
    let shape = "shape { Circle { radius } Square { side } }"
    let marks = "marks { Dot Circle { radius } }"
    let asked = "{ order { pay { Card { last4 } Cash { amount } } \{parts} \{record} \{shape} \{marks} } }"
    let req = Request { method: "POST", path: "/graphql", query: "", headers: [:], body: bytes(asked) }
    let Some(r) = graphqlHandle(req) else { return 1 }
    print(r.bodyText() ?? "")
    return 0
}
"#,
    );
    assert_eq!(
        run(&dir.join("ask.vyrn")).trim_end(),
        r#"{"data":{"order":{"pay":{"Card":{"last4":"4242"},"Cash":null},"parts":[{"Card":null,"Cash":{"amount":7}},{"Card":{"kind":"card"},"Cash":null}],"record":{"One":null,"Two":{"next":{"Cash":{"amount":8}}}},"shape":{"Circle":{"radius":3},"Square":null},"marks":[{"Dot":true,"Circle":null},{"Dot":null,"Circle":{"radius":4}}]}}}"#
    );
}

/// Each form a type may have in a contract, in an answer and in a parameter.
#[test]
fn a_graphql_document_names_only_types_it_defines() {
    let dir = gql_fixture(
        r#"import { panic } from "std/assert"
export type Card = { kind: "card", last4: String }
export type Cash = { kind: "cash", amount: Int64 }
export type Pay = Card | Cash
export type Circle = { radius: Int64 }
export type Square = { side: Int64 }
export type Dot = {}
export type Shape = Circle | Square
export type Mark = Circle | Dot
export type Done = Result<Circle, Square>
export type Box<T> = { held: T }
export type Each = {
    size: "S" | "M",
    sizes: Array<"S" | "M">,
    step: Option<1 | 2>,
    pay: Pay,
    shape: Shape,
    shapes: Array<Shape>,
    mark: Mark,
    done: Done,
    inline: Circle | Square,
    box: Box<Int64>,
    picked: Pick<Card, "last4">,
}
export fn each(req: Each) -> Each { return panic("only its document is read") }
"#,
    );
    let sdl = run(&dir.join("gql.vyrn"));
    sdl_definitions_are_valid(&sdl);
    for line in [
        "  kind: String!\n  last4",
        "  step: Int\n",
        "input ShapeInput {\n  Circle: CircleInput\n  Square: SquareInput\n}",
        "  shapes: [ShapeInput!]!\n",
        "  pay: JSON!\n",
    ] {
        assert!(sdl.contains(line), "{line} missing:\n{sdl}");
    }
}

/// A fixture directory holding just `contract.vyrn` and the SDL root.
fn gql_fixture(contract: &str) -> PathBuf {
    let n = COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("vyrn_gql_awkward_{}_{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    write(&dir.join("contract.vyrn"), contract);
    write(&dir.join("gql.vyrn"), GQL_ROOT);
    dir
}

/// Generates the SDL for `contract`, expecting a refusal, and returns the output.
fn gql_refusal(contract: &str) -> String {
    let dir = gql_fixture(contract);
    let out = vyrn()
        .arg("run")
        .arg(dir.join("gql.vyrn"))
        .output()
        .expect("run");
    let text =
        String::from_utf8_lossy(&out.stdout).to_string() + &String::from_utf8_lossy(&out.stderr);
    assert!(
        !out.status.success(),
        "the generator emitted a document it cannot define:\n{text}"
    );
    text
}

/// A zero-field record gets the `_placeholder: Boolean` field (the spec requires
/// one field). A name the document would define twice, or one with the
/// introspection-reserved `__`, is a generator `Error` rather than a rename,
/// because these names are the wire surface.
#[test]
fn graphql_sdl_answers_the_awkward_contract_instead_of_emitting_an_invalid_document() {
    // 1. A zero-field record, referenced by another type: repaired, not refused.
    let dir = gql_fixture(
        "/// A record with nothing in it.\n\
         export type Empty = {}\n\
         export type Wrap = { inner: Empty, label: String }\n\
         export fn getWrap() -> Wrap {\n\
         return Wrap { inner: Empty {}, label: \"hi\" }\n\
         }\n",
    );
    let sdl = run(&dir.join("gql.vyrn"));
    sdl_grammar_sane(&sdl);
    sdl_block_strings_wellformed(&sdl);
    sdl_definitions_are_valid(&sdl);
    assert!(
        sdl.contains("type Empty {\n  _placeholder: Boolean\n}"),
        "the empty object is not repaired:\n{sdl}"
    );
    assert!(
        sdl.contains("input EmptyInput {\n  _placeholder: Boolean\n}"),
        "the empty input twin is not repaired:\n{sdl}"
    );
    // The referencing field still names it, so the repair kept the graph whole.
    assert!(sdl.contains("inner: Empty!"), "reference lost:\n{sdl}");

    // 2. A contract type named `Query`, the generated root's name.
    let text = gql_refusal(
        "export type Query = { hits: Int64 }\n\
         export fn getQuery() -> Query { return Query { hits: 1 } }\n",
    );
    assert!(
        text.contains(
            "the GraphQL document would define `Query` twice — the contract's type `Query`, \
             and the generated query root"
        ),
        "the collision is not reported:\n{text}"
    );

    // 3. A record `Foo` beside a type `FooInput`: the twin's name, taken.
    let text = gql_refusal(
        "export type Foo = { a: Int64 }\n\
         export type FooInput = { b: Int64 }\n\
         export fn getFoo() -> Foo { return Foo { a: 1 } }\n",
    );
    assert!(
        text.contains("would define `FooInput` twice"),
        "the input-twin collision is not reported:\n{text}"
    );

    // 4. `JSON`, the scalar the document always defines.
    let text = gql_refusal(
        "export type JSON = { a: Int64 }\n\
         export fn getJson() -> JSON { return JSON { a: 1 } }\n",
    );
    assert!(
        text.contains("would define `JSON` twice"),
        "the built-in scalar collision is not reported:\n{text}"
    );

    // 5. A name reserved by the target grammar: `__` is the introspection prefix.
    for (ty, field, procedure) in [
        ("__Secret", "a", "getSecret"),
        ("Secret", "__a", "getSecret"),
        ("Secret", "a", "__getSecret"),
    ] {
        let text = gql_refusal(&format!(
            "export type {ty} = {{ {field}: Int64 }}\n\
             export fn {procedure}() -> {ty} {{ return {ty} {{ {field}: 1 }} }}\n",
        ));
        assert_eq!(
            text.matches("reserved for introspection").count(),
            1,
            "one mistake, one diagnostic:\n{text}"
        );
    }

    // 6. Names differing only by case are distinct in GraphQL: the check is a
    //    collision check, not a similarity check.
    let dir = gql_fixture(
        "export type Item = { a: Int64 }\n\
         export type ITEM = { b: Int64 }\n\
         export fn getItem() -> Item { return Item { a: 1 } }\n",
    );
    let sdl = run(&dir.join("gql.vyrn"));
    sdl_definitions_are_valid(&sdl);
    for name in [
        "type Item {",
        "input ItemInput {",
        "type ITEM {",
        "input ITEMInput {",
    ] {
        assert!(sdl.contains(name), "{name} missing:\n{sdl}");
    }
}

/// The document with every `"""..."""` description removed. `\"""` is the sole
/// block-string escape, so a body ending in a backslash never closes; the scan
/// reports that rather than returning a truncated document.
fn sdl_without_descriptions(sdl: &str) -> String {
    let b = sdl.as_bytes();
    let n = b.len();
    let is_tq = |j: usize| j + 2 < n && b[j] == b'"' && b[j + 1] == b'"' && b[j + 2] == b'"';
    let mut out = String::new();
    let mut i = 0;
    while i < n {
        if is_tq(i) {
            let opened = i;
            i += 3;
            while i < n && !is_tq(i) {
                i += if b[i] == b'\\' && i + 3 < n && b[i + 1] == b'"' {
                    4
                } else {
                    1
                };
            }
            assert!(
                i < n,
                "the block-string description at byte {opened} never closes — its \
                 last bytes read as the `\\\"\"\"` escape, so a parser swallows every \
                 definition after it:\n{sdl}"
            );
            i += 3;
        } else {
            out.push(b[i] as char);
            i += 1;
        }
    }
    out
}

/// Checks the rules balanced braces cannot see: no definition has an empty body, no
/// name is defined twice, and each reference names a definition that may stand there.
/// The rest of the grammar is not checked; a `graphql-js` parse would subsume this.
fn sdl_definitions_are_valid(sdl: &str) {
    let body = sdl_without_descriptions(sdl).replace("\r\n", "\n");
    assert!(
        !body.contains("{\n}"),
        "a definition with no fields (a parser reports `Expected Name, found }}`):\n{sdl}"
    );
    let mut seen: Vec<&str> = Vec::new();
    for line in body.lines() {
        let t = line.trim();
        let mut tokens = t.split_whitespace();
        let kind = tokens.next().unwrap_or("");
        if !["type", "input", "enum", "scalar", "interface", "union"].contains(&kind) {
            continue;
        }
        let name = tokens.next().unwrap_or("").trim_end_matches('{');
        assert!(
            !seen.contains(&name),
            "`{name}` is defined twice in the document:\n{sdl}"
        );
        seen.push(name);
    }
    assert!(seen.len() >= 2, "no definitions found in:\n{sdl}");
    sdl_references_are_valid(&body);
}

/// Checks that each field's type is a built-in scalar or a definition, and that an
/// input position names no `type` and an output position no `input`.
fn sdl_references_are_valid(body: &str) {
    let mut kinds: HashMap<&str, &str> = ["Int", "Float", "String", "Boolean", "ID"]
        .map(|n| (n, "scalar"))
        .into();
    for line in body.lines() {
        let mut words = line.split_whitespace();
        if let (false, Some(kind), Some(name)) = (line.starts_with(' '), words.next(), words.next())
        {
            kinds.insert(name, kind);
        }
    }
    let mut within = "";
    for line in body.lines() {
        let Some(field) = line.strip_prefix("  ") else {
            within = line.split(' ').next().unwrap_or("");
            continue;
        };
        if within == "enum" {
            continue;
        }
        let (input, output) = match field.split_once("): ") {
            Some((args, ret)) => (args.split_once(": ").map(|a| a.1), Some(ret)),
            None => {
                let of = field.split_once(": ").map(|a| a.1);
                if within == "input" {
                    (of, None)
                } else {
                    (None, of)
                }
            }
        };
        for (of, wrong) in [(input, "type"), (output, "input")] {
            let Some(of) = of else { continue };
            let name = of.trim_matches(['[', ']', '!']);
            let kind = kinds.get(name).copied();
            assert!(
                kind.is_some_and(|k| k != wrong),
                "`{}`: `{name}` is {kind:?}:\n{body}",
                line.trim()
            );
        }
    }
}

/// Each procedure has the responses its router gives, and a rule that calls a function is a
/// comment in its schema, not an error.
#[test]
fn an_openapi_document_says_what_the_router_answers() {
    let dir = fixture();
    write(
        &dir.join("a.vyrn"),
        r#"fn prime(n: Int64) -> Bool {
    return n == 2 || n == 3
}

export type Prime = Int64 where isPrime: prime(value)

export type Book = { export p: Prime }

export fn add(req: Book) -> Book {
    return req.copy()
}

export mut fn reset() {}
"#,
    );
    write(
        &dir.join("t.vyrn"),
        r#"import { openapi } from "std/web/openapi"
import { rpcServer } from "std/web/rpc"
import { openapiJson } from openapi("./a")
import { rpcHandle } from rpcServer("./a")
import { Request } from "std/http"
import { print } from "std/io"

fn main() -> Int64 {
    print(openapiJson())
    for path in ["/rpc/add", "/rpc/reset"] {
        let asked = Request {
            method: "POST",
            path: path.copy(),
            query: "",
            headers: [:],
            body: bytes("{\"p\":\"x\"}"),
        }
        if let Some(r) = rpcHandle(asked) {
            print("\{r.status} \{r.bodyText() ?? ""}")
        }
    }
    return 0
}
"#,
    );
    let out = run(&dir.join("t.vyrn"));
    let mut said = out.lines().rev();
    assert_eq!(said.next(), Some("204 "));
    let refused = said.next().expect("the refusal");
    for field in ["\"issues\"", "\"path\"", "\"rule\"", "\"values\""] {
        assert!(refused.contains(field) && out.contains(field), "{refused}");
    }
    let doc: String = out.split_whitespace().collect();
    for want in [
        r#""/rpc/reset":{"post":{"operationId":"reset","responses":{"204":{"description":"success,withnobody"}}}}"#,
        r##""422":{"description":"requestvalidationfailed","content":{"application/json":{"schema":{"$ref":"#/components/schemas/RpcIssues"}}}}"##,
        r#""required":["path","rule","values"]"#,
        r#""Prime":{"$id":"Prime","$schema":"https://json-schema.org/draft/2020-12/schema","type":"integer","$comment":"constrainedby:prime(..)"}"#,
    ] {
        assert!(doc.contains(want), "{want}\n{out}");
    }
}
