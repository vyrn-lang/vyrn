//! Tests for the `.vyx` component compiler, the `std/vyx` generators,
//! through the `vyrn` binary. Generation runs with the cache disabled so a stale entry
//! never masks a regression.

use crate::common;

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

fn repo_file(rel: &str) -> PathBuf {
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

static COUNTER: AtomicUsize = AtomicUsize::new(0);

/// A fresh scratch directory with an empty `comp/` for a test's `.vyx` fixtures.
fn scratch(tag: &str) -> PathBuf {
    let n = COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("vyrn_vyx_{tag}_{}_{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("comp")).unwrap();
    dir
}

fn write(path: &Path, body: &str) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    std::fs::write(path, body).unwrap();
}

/// The one-line app that imports a view function from the generator over `./comp`.
const APP: &str = "import { components } from \"std/vyx\"\n\
     import { widget } from components(\"./comp\")\n\
     fn main() -> Int64 { return 0 }\n";

fn run_app(dir: &Path) -> (bool, String) {
    let out = vyrn()
        .arg("run")
        .arg(dir.join("app.vyrn"))
        .output()
        .expect("run");
    let combined =
        String::from_utf8_lossy(&out.stderr).to_string() + &String::from_utf8_lossy(&out.stdout);
    (out.status.success(), combined)
}

#[test]
fn emit_gen_shows_the_synthesized_component_module() {
    let demo = repo_file("examples/vyxdemo.vyrn");
    let out = vyrn()
        .arg("emit-gen")
        .arg(&demo)
        .output()
        .expect("emit-gen");
    assert!(
        out.status.success(),
        "emit-gen failed:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let src = String::from_utf8_lossy(&out.stdout);

    assert!(
        src.contains("export fn row(item: Item) -> Html"),
        "row signature:\n{src}"
    );
    assert!(
        src.contains("export fn listing(items: Array<Item>) -> Html"),
        "listing signature:\n{src}"
    );
    assert!(
        src.contains("export fn panel(title: String, children: consume Array<Html>) -> Html"),
        "panel signature:\n{src}"
    );

    // A script import is copied as written and resolves beside its `.vyx`.
    assert!(
        src.contains("import { Item } from \"./models\""),
        "copied import:\n{src}"
    );

    assert!(src.contains("for it in items {"), "for loop:\n{src}");
    assert!(
        src.contains("keyed((it.id).toString()"),
        "keyed push:\n{src}"
    );
    assert!(
        src.contains("vyxKr_0_f.push(row(\n            it,\n        ))"),
        "internal component call:\n{src}"
    );

    assert!(
        src.contains("let vyxKr_2_a1: Attr = On(\"click\", vyxEvent.onMouse(event -> {\n        let item = vyxKr_2_a1_item\n        removeRow(item.id)\n    }))"),
        "event lowering:\n{src}"
    );
    assert!(
        src.contains("setQty(item, event.value)"),
        "input event:\n{src}"
    );
    assert!(src.contains("Cls(\"row\")"), "class -> Cls:\n{src}");
    assert!(
        src.contains("for vyxCh in consume children {"),
        "children splice:\n{src}"
    );
    assert!(src.contains("Raw("), "{{@raw}} -> Raw:\n{src}");
}

#[test]
fn unclosed_element_fails_naming_the_file_and_line() {
    let dir = scratch("unclosed");
    write(
        &dir.join("comp/Widget.vyx"),
        "<template>\n<li>oops\n</template>\n",
    );
    write(&dir.join("app.vyrn"), APP);
    let (ok, err) = run_app(&dir);
    assert!(!ok, "an unclosed element must fail to load");
    assert!(
        err.contains("is never closed"),
        "unclosed diagnostic:\n{err}"
    );
    assert!(
        err.contains("Widget.vyx:2:1"),
        "diagnostic is anchored in the file, at the line:\n{err}"
    );
}

#[test]
fn missing_for_key_fails_naming_the_file() {
    let dir = scratch("nokey");
    write(
        &dir.join("comp/Widget.vyx"),
        "<template>\n<ul>\n<li v-for=\"x in xs\">{{ x }}</li>\n</ul>\n</template>\n",
    );
    write(&dir.join("app.vyrn"), APP);
    let (ok, err) = run_app(&dir);
    assert!(!ok, "a keyless {{#for}} must fail to load");
    assert!(
        err.contains("has no `:key`"),
        "missing-key diagnostic:\n{err}"
    );
    assert!(
        err.contains("Widget.vyx:3:1"),
        "diagnostic is anchored in the file, at the line:\n{err}"
    );
}

#[test]
fn unknown_component_fails_naming_the_tag() {
    let dir = scratch("unknowncomp");
    write(
        &dir.join("comp/Widget.vyx"),
        "<template>\n<ul><Missing :x=\"1\"/></ul>\n</template>\n",
    );
    write(&dir.join("app.vyrn"), APP);
    let (ok, err) = run_app(&dir);
    assert!(!ok, "an unknown component tag must fail to load");
    assert!(
        err.contains("names no component"),
        "unknown-component diagnostic:\n{err}"
    );
    assert!(err.contains("Missing"), "diagnostic names the tag:\n{err}");
}

/// The code of an event is checked where it stands, as an expression of the template is.
#[test]
fn a_wrong_event_is_refused_at_its_attribute() {
    const PICK: &str = "fn pick(id: Int64) {}\n";
    for (tag, call, says) in [
        (
            "evname",
            "@clik=\"pick(1)\"",
            "`@clik` is no event a browser sends",
        ),
        (
            "evbare",
            "@click=\"pick\"",
            "`@click` names `pick` and does not call it",
        ),
        ("evempty", "@click", "`@click` runs nothing"),
        ("evmissing", "@click=\"pik(1)\"", "pik"),
        (
            "evtype",
            "@click='pick(\"a\")'",
            "expects Int64, found String",
        ),
        ("evfield", "@click=\"pick(event.value)\"", "value"),
        ("evplain", "@focus=\"pick(event.button)\"", "event"),
    ] {
        let dir = scratch(tag);
        write(
            &dir.join("comp/Widget.vyx"),
            &format!(
                "<script>\n{PICK}</script>\n<template>\n<button {call}>x</button>\n</template>\n"
            ),
        );
        write(&dir.join("app.vyrn"), APP);
        let (ok, err) = run_app(&dir);
        assert!(!ok, "{call} must be refused");
        assert!(err.contains(says), "{call}:\n{err}");
        assert!(err.contains("Widget.vyx:5:"), "{call}, at its line:\n{err}");
    }
}

/// What is wrong with the code of a template is one error at its place, wherever the
/// code breaks and whichever step refuses it.
#[test]
fn wrong_template_code_is_one_error_at_its_place() {
    // `stopEvent` is not imported here, and the program links its module.
    const LINKED: &str = "import { mountedView } from \"std/web/dom\"\n";
    for (tag, node, says) in [
        (
            "oneclose",
            "<b @click=\"pick(1) }\">x</b>",
            "Widget.vyx:5:20: `}` closes no bracket",
        ),
        (
            "oneopen",
            "<b :title=\"f([1)\">x</b>",
            "Widget.vyx:5:16: `)` closes no bracket",
        ),
        (
            "onelast",
            "<b>{{ f(\")\" }}</b>",
            "Widget.vyx:5:8: `(` is never closed",
        ),
        (
            "oneentity",
            "<b @click=\"pick(&quot;x&quot;)\">x</b>",
            "Widget.vyx:5:12: unexpected token in expression: `&`",
        ),
        (
            "oneblock",
            "<b @click=\"{ pick(1) }\">x</b>",
            "Widget.vyx:5:12: unexpected token in expression: `{`",
        ),
        (
            "oneimport",
            "<b @click=\"stopEvent()\">x</b>",
            "Widget.vyx:5:12: function `stopEvent` is defined in `std/web/dom`",
        ),
    ] {
        let dir = scratch(tag);
        write(
            &dir.join("comp/Widget.vyx"),
            &format!(
                "<script>\nfn pick(id: Int64) {{}}\n</script>\n<template>\n{node}\n</template>\n"
            ),
        );
        write(&dir.join("app.vyrn"), &format!("{LINKED}{APP}"));
        let (ok, text) = check_app(&dir);
        assert!(!ok && text.contains(says), "{node}:\n{text}");
        let errors = text
            .lines()
            .filter(|l| !l.trim_start().starts_with("note:"));
        assert_eq!(errors.count(), 1, "{node}:\n{text}");
    }
}

/// `@pick` on a component is its prop `onPick`, whose type says what `event` is.
#[test]
fn a_component_event_fills_a_function_prop() {
    for (tag, call, says) in [
        ("cevok", "@pick=\"take(event)\"", ""),
        (
            "cevtype",
            "@pick=\"take(event)\" @done=\"take(event)\"",
            "event",
        ),
        ("cevmissing", "", "`<Item>` is given no `onPick`"),
        (
            "cevplain",
            "@pick=\"take(event)\" @label=\"take(1)\"",
            "its prop `onLabel`, which holds no function",
        ),
        (
            "cevnone",
            "@pick=\"take(event)\" @gone=\"take(1)\"",
            "no prop `onGone` takes it",
        ),
        (
            "cevtwice",
            "@pick=\"take(event)\" :onPick=\"take\"",
            "`:onPick` gives it too",
        ),
        (
            "cevboth",
            "@pick=\"take(event)\" @pick=\"take(1)\"",
            "`<Item>` is given its prop `onPick` twice",
        ),
    ] {
        let dir = scratch(tag);
        write(
            &dir.join("comp/Item.vyx"),
            "<script>\nprops { onPick: fn(Int64), onDone: fn() = () -> {}, onLabel: String = \"x\" }\n</script>\n\
             <template>\n<button @click=\"onPick(3)\" @blur=\"onDone()\">{{ onLabel }}</button>\n</template>\n",
        );
        write(
            &dir.join("comp/Widget.vyx"),
            &format!("<script>\nfn take(n: Int64) {{}}\n</script>\n<template>\n<p>\n<Item {call}/>\n</p>\n</template>\n"),
        );
        write(&dir.join("app.vyrn"), APP);
        let (ok, err) = run_app(&dir);
        assert_eq!(ok, says.is_empty(), "{call}:\n{err}");
        assert!(err.contains(says), "{call}:\n{err}");
    }
}

/// A fault of a `state` block is one of the `.vyx`, at its line.
#[test]
fn a_wrong_state_is_refused_in_the_component() {
    const BLOCK: &str = "state { n: Int64 = 0 }";
    for (tag, script, call, line, says) in [
        (
            "stmut",
            "let mut n = 0",
            "state.n = 1",
            3,
            "declare it in a `state { name: Type = value }` block",
        ),
        (
            "stbare",
            "state { n: Int64 }",
            "state.n = 1",
            3,
            "`n` has no starting value",
        ),
        (
            "sttwice",
            "state { n: Int64 = 0 }\nstate { m: Int64 = 0 }",
            "state.n = 1",
            1,
            "declares `state` more than once",
        ),
        (
            "sttype",
            "state { n: Int64 = title }",
            "state.n = 1",
            3,
            "declared Int64 but initializer is String",
        ),
        (
            "stfn",
            "state { n: fn() = () -> {} }",
            "state.n()",
            3,
            "not a codable type",
        ),
        ("stfield", BLOCK, "state.m = 1", 6, "has no field `m`"),
    ] {
        let dir = scratch(tag);
        write(
            &dir.join("comp/Widget.vyx"),
            &format!("<script>\nprops {{ title: String }}\n{script}\n</script>\n<template>\n<b @click=\"{call}\">x</b>\n</template>\n"),
        );
        write(&dir.join("app.vyrn"), APP);
        let (ok, err) = run_app(&dir);
        assert!(!ok, "{tag} compiled");
        assert!(err.contains(says), "{tag}:\n{err}");
        if line > 1 {
            assert!(
                err.contains(&format!("Widget.vyx:{line}:")),
                "{tag}, at its line:\n{err}"
            );
        }
    }
}

/// A component without state passes on the place of one inside it, through a shared
/// folder too. Each calls its state type `State`.
#[test]
fn a_component_with_state_is_found_through_those_without() {
    let dir = kit_project("kitstate", "<Tone/><Own/>");
    let holder = |start: &str| {
        format!("<script>\nstate {{ n: Int64 = {start} }}\nfn {start}(state: modify State) {{ state.n = 0 }}\n</script>\n<template><i @click=\"{start}(state)\">{{{{ state.n }}}}</i></template>")
    };
    write(
        &dir.join("kit/Mark.vyx"),
        &holder("seven").replace("= seven", "= 7"),
    );
    write(
        &dir.join("c/Own.vyx"),
        &holder("eight").replace("= eight", "= 8"),
    );
    let (ok, out) = run_app(&dir);
    assert!(ok, "{out}");
    assert!(out.contains(">7</i>") && out.contains(">8</i>"), "{out}");
    let gen = vyrn()
        .arg("emit-gen")
        .arg(dir.join("app.vyrn"))
        .output()
        .expect("emit-gen");
    let gen = String::from_utf8_lossy(&gen.stdout).to_string();
    assert!(gen.contains("vyxKit.tone_at("), "{gen}");
    assert!(!gen.contains("local_at("), "{gen}");
}

/// A page passes a place to a component of its own folder that has state, or that holds
/// one of the kit's that does, in a loop too.
#[test]
fn a_page_finds_state_in_its_own_folder_and_past_it() {
    let dir = scratch("ownstate");
    let holder = |n: i32| {
        format!("<script>\nstate {{ n: Int64 = {n} }}\n</script>\n<template><i @click=\"state.n = 0\">{{{{ state.n }}}}</i></template>")
    };
    write(&dir.join("kit/Mark.vyx"), &holder(7));
    write(&dir.join("parts/Held.vyx"), &holder(8));
    write(
        &dir.join("parts/Through.vyx"),
        "<template><b><Mark/></b></template>",
    );
    write(
        &dir.join("parts/Plain.vyx"),
        "<template><u>plain</u></template>",
    );
    write(
        &dir.join("pages/index.vyx"),
        "<template><main><Held/><Through/><Plain/><Held v-for=\"k in [1, 2]\" :key=\"k\"/></main></template>",
    );
    write(
        &dir.join("app.vyrn"),
        r#"import { pages } from "std/web/pages"
import { route } from pages("./pages", "./parts", "./kit")
import { print } from "std/io"
import { Request } from "std/http"

fn main() -> Int64 {
    print(route(Request { method: "GET", path: "/", query: "", headers: [:], body: [] }).bodyText() ?? "")
    return 0
}
"#,
    );
    let (ok, out) = run_app(&dir);
    assert!(ok, "{out}");
    assert!(
        out.contains("<main><i>8</i><b><i>7</i></b><u>plain</u><i data-key=\"1\">8</i>"),
        "{out}"
    );
    let gen = vyrn()
        .arg("emit-gen")
        .arg(dir.join("app.vyrn"))
        .output()
        .expect("emit-gen");
    let gen = String::from_utf8_lossy(&gen.stdout).to_string();
    for call in ["vyxOwn.held_at(", "vyxOwn.through_at(", "vyxKit.mark_at("] {
        assert!(gen.contains(call), "{call}: {gen}");
    }
    assert!(!gen.contains("plain_at("), "{gen}");
}

/// Components declare the same names, each its own: in a hole of a string, in a type, an
/// event and an argument, past a field, a label and a loop variable of the name. A prop may
/// have the name of a `std/html` function the module calls.
#[test]
fn components_declare_the_same_names() {
    let dir = scratch("ownnames");
    write(
        &dir.join("c/A.vyx"),
        r#"<script>
props { row: Row, on: String, text: String = "t" }
state { on: Bool = false }
type Row = { toggle: Int64, label: String }
fn toggle(state: modify State) { state.on = !state.on }
fn label(r: Row) -> String {
  let label = "a"
  return "\{label} \{mark(r)} \{r.label}"
}
fn marks() -> Array<String> { return ["z"] }
fn mark(r: Row) -> String { return "A" + r.toggle.toString() }
</script>
<template><b @click="toggle(state)">{{ label(row) }} {{ "\{mark(row)}" }}<i v-for="mark in marks()" :key="mark">{{ mark }}</i>{{ text }}</b></template>
"#,
    );
    write(
        &dir.join("c/B.vyx"),
        r#"<script>
import { row } from "../r"
state { on: Bool = false }
type Row = { toggle: Int64, label: String }
fn toggle(state: modify State) { state.on = true }
fn mark(r: Row) -> String { return "B" + r.label }
fn a() -> String { return "own a" }
</script>
<template><p @click="toggle(state)">{{ mark(Row { toggle: 1, label: a() }) }}<A :row="Row { toggle: row(), label: a() }" on="x"/></p></template>
"#,
    );
    write(&dir.join("vyrn.json"), "{}");
    write(
        &dir.join("r.vyrn"),
        "export fn row() -> Int64 { return 7 }\n",
    );
    write(
        &dir.join("app.vyrn"),
        r#"import { components } from "std/vyx"
import { print } from "std/io"
import { toHtmlString } from "std/html"
import { b } from components("./c")
fn main() -> Int64 {
    print(toHtmlString(b()))
    return 0
}
"#,
    );
    let (ok, out) = run_app(&dir);
    assert!(ok, "{out}");
    assert!(
        out.contains("Bown a") && out.contains("a A7 own a A7") && out.contains("z</i>t<"),
        "{out}"
    );
}

/// A page's state starts from what the page loaded.
#[test]
fn a_page_and_its_layout_have_state() {
    let dir = scratch("pagestate");
    write(
        &dir.join("pages/index.vyx"),
        r#"<script>
import { Query, query } from "std/web/pages"
type Data = { n: Int64 }
state { at: Int64 = next(data.n) }
fn next(n: Int64) -> Int64 { return n + 1 }
fn fetch() -> Validation<Data> { return Valid(Data { n: 3 }) }
export fn data() -> Query<Validation<Data>> { return query(fetch) }
</script>
<template><b @click="state.at = 0">{{ state.at }}</b></template>
"#,
    );
    write(
        &dir.join("pages/layout.vyx"),
        "<script>\nstate { wide: Bool = true }\n</script>\n<template><div @click=\"state.wide = false\"><i v-if=\"state.wide\">wide</i><slot/></div></template>\n",
    );
    write(
        &dir.join("app.vyrn"),
        r#"import { pages, pagesClient } from "std/web/pages"
import { route } from pages("./pages")
import * as client from pagesClient("./pages")
import { print } from "std/io"
import { Request } from "std/http"

fn main() -> Int64 {
    print(route(Request { method: "GET", path: "/", query: "", headers: [:], body: [] }).bodyText() ?? "")
    return 0
}
"#,
    );
    let (ok, out) = run_app(&dir);
    assert!(ok, "{out}");
    assert!(out.contains("<div><i>wide</i><b>4</b></div>"), "{out}");
}

#[test]
fn multiple_roots_fail() {
    let dir = scratch("roots");
    write(
        &dir.join("comp/Widget.vyx"),
        "<template>\n<li>a</li>\n<li>b</li>\n</template>\n",
    );
    write(&dir.join("app.vyrn"), APP);
    let (ok, err) = run_app(&dir);
    assert!(!ok, "a template with multiple roots must fail to load");
    assert!(
        err.contains("holds more than one root element"),
        "multiple-roots diagnostic:\n{err}"
    );
}

#[test]
fn malformed_props_fails() {
    let dir = scratch("props");
    // A props block missing its opening brace.
    write(
        &dir.join("comp/Widget.vyx"),
        "<script>\nprops item: Item\n</script>\n<template><li>x</li></template>\n",
    );
    write(&dir.join("app.vyrn"), APP);
    let (ok, err) = run_app(&dir);
    assert!(!ok, "a malformed props block must fail to load");
    assert!(err.contains("`props`"), "bad-props diagnostic:\n{err}");
}

#[test]
fn props_before_import_fails_naming_the_file_and_line() {
    let dir = scratch("importsfirst");
    // A `props` block ahead of the import violates the imports-first rule.
    write(
        &dir.join("comp/Widget.vyx"),
        "<script>\nprops { x: Int64 }\nimport { t } from \"../s\"\n</script>\n<template><li>{{ x }}</li></template>\n",
    );
    write(&dir.join("app.vyrn"), APP);
    let (ok, err) = run_app(&dir);
    assert!(!ok, "a props block before an import must fail to load");
    assert!(
        err.contains("an `import` sits after the `props` block"),
        "imports-first diagnostic:\n{err}"
    );
    assert!(
        err.contains("Widget.vyx:3:1"),
        "diagnostic is anchored in the file, at the import's line:\n{err}"
    );
}

#[test]
fn imports_before_props_loads_and_runs() {
    let dir = scratch("importsok");
    write(&dir.join("s.vyrn"), "export type T = { v: Int64 }\n");
    write(
        &dir.join("comp/Widget.vyx"),
        "<script>\nimport { T } from \"../s\"\nprops { x: T }\n</script>\n<template><li>{{ x.v }}</li></template>\n",
    );
    write(&dir.join("app.vyrn"), APP);
    let (ok, err) = run_app(&dir);
    assert!(ok, "imports-first must load and run:\n{err}");
}

#[test]
fn missing_template_section_fails() {
    let dir = scratch("notemplate");
    write(
        &dir.join("comp/Widget.vyx"),
        "<script>props { x: Int64 }</script>\n",
    );
    write(&dir.join("app.vyrn"), APP);
    let (ok, err) = run_app(&dir);
    assert!(!ok, "a .vyx with no <template> must fail to load");
    assert!(
        err.contains("has no `<template>` section"),
        "no-template diagnostic:\n{err}"
    );
}

/// The diagnostic lands on the `.vyx` at the expression's column, with the
/// generated location as a note.
#[test]
fn type_error_in_template_expression_remaps_to_the_vyx() {
    let dir = scratch("remap");
    // `Row` has `title`; the template mistypes it as `titel`. The interpolation
    // is on line 6 as `<li>{{ item.titel }}`; `<li>{{ ` is 7 chars, so `item`
    // begins at column 8.
    write(
        &dir.join("comp/Widget.vyx"),
        "<script>\ntype Row = { title: String }\nprops { item: Row }\n</script>\n<template>\n<li>{{ item.titel }}</li>\n</template>\n",
    );
    write(&dir.join("app.vyrn"), APP);
    let (ok, err) = run_app(&dir);
    assert!(!ok, "a template type error must fail to load");
    assert!(err.contains("Widget.vyx:6:8:"), "remapped location:\n{err}");
    assert!(err.contains("titel"), "carries the checker message:\n{err}");
    assert!(
        err.contains("note: in generated code"),
        "keeps the generated note:\n{err}"
    );
    assert!(
        !err.contains("generated by components(\"./comp\") at app.vyrn:6:"),
        "not the banner:\n{err}"
    );
}

#[test]
fn an_at_rule_of_declarations_is_copied_as_written() {
    const FACE: &str = "@font-face { font-family: x; src: y }";
    let dir = scratch("fontface");
    write(
        &dir.join("comp/Widget.vyx"),
        &format!(
            "<template>\n<p class=\"a\">x</p>\n</template>\n<style>\n{FACE}\n@media print {{ .a {{ b: c }} @page {{ margin: 0 }} }}\n</style>\n"
        ),
    );
    write(
        &dir.join("app.vyrn"),
        "import { vyxCss } from components(\"./comp\")\nimport { components } from \"std/vyx\"\nimport { print } from \"std/io\"\nfn main() -> Int64 {\nfor css in vyxCss() { print(css) }\nreturn 0\n}\n",
    );
    let (ok, out) = run_app(&dir);
    assert!(ok && out.contains(FACE), "{out}");
    assert!(out.contains("@page { margin: 0 }"), "{out}");
}

#[test]
fn a_directive_on_a_template_element_is_refused() {
    let dir = scratch("tmplfor");
    write(
        &dir.join("comp/Widget.vyx"),
        "<template>\n<ul>\n<template v-for=\"n in [1, 2]\" :key=\"n\"><li>{{ n }}</li></template>\n</ul>\n</template>\n",
    );
    write(&dir.join("app.vyrn"), APP);
    let (ok, err) = run_app(&dir);
    assert!(!ok, "a browser shows no <template>:\n{err}");
    assert!(
        err.contains("Widget.vyx:3:") && err.contains("put `v-for` on each element inside it"),
        "{err}"
    );
}

#[test]
fn a_string_given_to_v_html_is_refused_at_the_attribute() {
    let dir = scratch("vhtml");
    write(
        &dir.join("comp/Widget.vyx"),
        "<script>\nprops { body: String }\n</script>\n\n<template>\n<div v-html=\"body\"></div>\n</template>\n",
    );
    write(&dir.join("app.vyrn"), APP);
    let (ok, err) = run_app(&dir);
    assert!(!ok, "a String is not markup:\n{err}");
    assert!(
        err.contains("Widget.vyx:6:14: argument expects Markup, found String"),
        "{err}"
    );
}

/// The origin map maps generated source to user source, so an origin that climbs
/// out of the project is malformed. The diagnostic stays at its
/// generated location and says why.
#[test]
fn an_origin_pointing_outside_the_project_is_not_a_map() {
    let dir = scratch("escape");
    write(
        &dir.join("gen.vyrn"),
        "export gen fn bad(x: String) -> Code {\n\
         let f = vyrn\"export fn f() -> Int64 { return true }\\n\"\n\
         return at(f, \"../../../../../../../../outside.vyx\", 1, 1)\n\
         }\n",
    );
    write(
        &dir.join("app.vyrn"),
        "import { bad } from \"./gen\"\n\
         import { f } from bad(\"x\")\n\
         fn main() -> Int64 { return 0 }\n",
    );
    let out = vyrn()
        .arg("run")
        .arg(dir.join("app.vyrn"))
        .output()
        .expect("run");
    let err = String::from_utf8_lossy(&out.stderr).to_string();
    assert!(!out.status.success(), "the type error still fails the load");
    assert!(
        !err.contains("outside.vyx:1:1:"),
        "the diagnostic is not attributed to a file outside the project:\n{err}"
    );
    assert!(
        err.contains("note: malformed origin"),
        "the refusal says why:\n{err}"
    );
    assert!(
        err.contains("generated by bad"),
        "the diagnostic is never lost:\n{err}"
    );
}

/// A stray `\` in a template expression stops the lexer on the synthesized module.
/// The origin map is built before lexing, so the error still lands on the
/// `.vyx`, with the generated location as a note.
#[test]
fn lex_error_in_template_expression_remaps_to_the_vyx() {
    let dir = scratch("lexremap");
    // `<li>{{ ` is 7 chars, so the expression starts at column 8 of line 2.
    write(
        &dir.join("comp/Widget.vyx"),
        "<template>\n<li>{{ oops(\\) }}</li>\n</template>\n",
    );
    write(&dir.join("app.vyrn"), APP);
    let (ok, err) = run_app(&dir);
    assert!(
        !ok,
        "a stray backslash in a template expression must fail the load"
    );
    assert!(
        err.contains("Widget.vyx:2:8:"),
        "remapped to the .vyx position:\n{err}"
    );
    assert!(
        err.contains("unexpected character"),
        "carries the lexer message:\n{err}"
    );
    assert!(
        err.contains("note: in generated code"),
        "keeps the generated note:\n{err}"
    );
    assert!(
        !err.starts_with("generated by components"),
        "no longer reported at the banner alone:\n{err}"
    );
}

#[test]
fn parse_error_in_template_expression_remaps_to_the_vyx() {
    let dir = scratch("parseremap");
    write(
        &dir.join("comp/Widget.vyx"),
        "<template>\n<li>{{ 1 + + * 2 }}</li>\n</template>\n",
    );
    write(&dir.join("app.vyrn"), APP);
    let (ok, err) = run_app(&dir);
    assert!(
        !ok,
        "a syntactically broken template expression must fail the load"
    );
    assert!(
        err.contains("Widget.vyx:2:8:"),
        "remapped to the .vyx position:\n{err}"
    );
    assert!(
        err.contains("note: in generated code"),
        "keeps the generated note:\n{err}"
    );
}

/// An error on a line no origin governs keeps its generated location: a
/// generated location beats a wrong one. The generator's origin starts after
/// the broken line, so that line is ungoverned.
#[test]
fn ungoverned_generated_glue_keeps_its_generated_location() {
    let dir = scratch("glue");
    write(
        &dir.join("gen.vyrn"),
        // Line 1 of the OUTPUT holds a type error and is governed by nothing;
        // the origin starts after it.
        "export gen fn glue(x: String) -> Code {\n\
         let g = vyrn\"export fn g() -> Int64 { return 1 }\\n\"\n\
         return vyrn\"export fn f() -> Int64 { return true }\\n\" + at(g, \"./a.vyx\", 1, 1)\n\
         }\n",
    );
    write(
        &dir.join("app.vyrn"),
        "import { glue } from \"./gen\"\n\
         import { f } from glue(\"x\")\n\
         fn main() -> Int64 { return 0 }\n",
    );
    let out = vyrn()
        .arg("run")
        .arg(dir.join("app.vyrn"))
        .output()
        .expect("run");
    let err = String::from_utf8_lossy(&out.stderr).to_string();
    assert!(!out.status.success(), "the type error must fail the load");
    assert!(
        err.contains("return type mismatch"),
        "the diagnostic survives:\n{err}"
    );
    assert!(
        err.contains("generated by glue"),
        "kept at the generated location:\n{err}"
    );
    assert!(
        !err.contains("a.vyx"),
        "not attributed to an unrelated origin:\n{err}"
    );
}

/// `APP` through the themed generator; `./theme.json` resolves relative to
/// the app, like `./comp`.
const THEMED_APP: &str = "import { components } from \"std/vyx\"\n\
     import { widget } from components(\"./comp\", \"\", \"./theme.json\")\n\
     fn main() -> Int64 { return 0 }\n";

/// A minimal theme: `flex` and `p-2` derive from it, and the safelist adds two bespoke
/// names that have no CSS rule.
const THEME_JSON: &str = "{ \"colors\": { \"brand\": \"#123456\" },\n\
     \"spacing\": { \"2\": \"0.5rem\" },\n\
     \"safelist\": [\"card\", \"book-row\"] }\n";

/// A static `class` literal is checked against `UtilityClasses` and gets its own column-exact
/// origin.
#[test]
fn themed_typo_class_remaps_to_the_vyx_column() {
    let dir = scratch("themed_typo");
    // `<li class="` is 11 chars, so `flx` starts at column 12. `flx` is neither a
    // derived utility nor safelisted.
    write(
        &dir.join("comp/Widget.vyx"),
        "<template>\n<li class=\"flx\">x</li>\n</template>\n",
    );
    write(&dir.join("theme.json"), THEME_JSON);
    write(&dir.join("app.vyrn"), THEMED_APP);
    let (ok, err) = run_app(&dir);
    assert!(!ok, "a typo'd utility class must fail the load");
    assert!(
        err.contains("Widget.vyx:2:12:"),
        "remapped to the class column:\n{err}"
    );
    assert!(err.contains("flx"), "carries the offending class:\n{err}");
    assert!(
        err.contains("note: in generated code"),
        "keeps the generated note:\n{err}"
    );
}

/// The safelist adds `card` to the checked vocabulary; a bound `:class` coerces at
/// runtime.
#[test]
fn themed_safelist_and_utilities_check_and_run() {
    let dir = scratch("themed_ok");
    write(
        &dir.join("comp/Widget.vyx"),
        "<script>props { cls: String }</script>\n\
         <template>\n\
         <li class=\"card flex p-2\"><span :class=\"cls\">x</span></li>\n\
         </template>\n",
    );
    write(&dir.join("theme.json"), THEME_JSON);
    write(&dir.join("app.vyrn"), THEMED_APP);
    let (ok, err) = run_app(&dir);
    assert!(
        ok,
        "a safelisted + utility class mix must load and run:\n{err}"
    );
}

/// `vyxTheme.cls` returns `Cls(c)`, so the themed module runs the same as the bare one.
#[test]
fn themed_emit_gen_routes_class_through_vyx_theme() {
    let dir = scratch("themed_emit");
    write(
        &dir.join("comp/Widget.vyx"),
        "<template>\n<li class=\"card\">x</li>\n</template>\n",
    );
    write(&dir.join("theme.json"), THEME_JSON);
    write(&dir.join("app.vyrn"), THEMED_APP);
    let out = vyrn()
        .arg("emit-gen")
        .arg(dir.join("app.vyrn"))
        .output()
        .expect("emit-gen");
    assert!(
        out.status.success(),
        "emit-gen failed:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let src = String::from_utf8_lossy(&out.stdout);
    assert!(
        src.contains("import * as vyxTheme from utilityCss(\"./theme.json\")"),
        "themed import:\n{src}"
    );
    assert!(
        src.contains("vyxTheme.cls(\"card\")"),
        "class routed through vyxTheme.cls:\n{src}"
    );
}

#[test]
fn demo_tests_run_green() {
    let demo = repo_file("examples/vyxdemo.vyrn");
    let out = vyrn().arg("test").arg(&demo).output().expect("vyrn test");
    let combined =
        String::from_utf8_lossy(&out.stdout).to_string() + &String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "demo tests failed:\n{combined}");
    assert!(
        combined.contains("2 passed, 0 failed"),
        "expected 2 green tests:\n{combined}"
    );
}

#[test]
fn audit_comment_mentioning_props_is_ignored() {
    let dir = scratch("audit_comment_props");
    write(
        &dir.join("comp/Widget.vyx"),
        "<script>\n// the props for this widget's template are below\nprops { title: String }\n</script>\n<template><li>{{ title }}</li></template>\n",
    );
    write(&dir.join("app.vyrn"), APP);
    let out = vyrn()
        .arg("emit-gen")
        .arg(dir.join("app.vyrn"))
        .output()
        .expect("emit-gen");
    assert!(
        out.status.success(),
        "emit-gen failed:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let src = String::from_utf8_lossy(&out.stdout);
    assert!(
        src.contains("export fn widget(title: String) -> Html"),
        "one prop only:\n{src}"
    );
}

#[test]
fn audit_helper_named_props_is_not_a_block() {
    let dir = scratch("audit_ident_props");
    write(
        &dir.join("comp/Widget.vyx"),
        "<script>\nfn f() -> Int64 {\nlet props = 5\nreturn props\n}\n</script>\n<template><li>{{ f() }}</li></template>\n",
    );
    write(&dir.join("app.vyrn"), APP);
    let out = vyrn()
        .arg("emit-gen")
        .arg(dir.join("app.vyrn"))
        .output()
        .expect("emit-gen");
    assert!(
        out.status.success(),
        "emit-gen failed:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let src = String::from_utf8_lossy(&out.stdout);
    assert!(
        src.contains("export fn widget() -> Html"),
        "no phantom props:\n{src}"
    );
    assert!(
        src.contains("let props = 5"),
        "helper passes through:\n{src}"
    );
}

#[test]
fn audit_literal_brace_in_text_stays_literal() {
    let dir = scratch("audit_brace");
    write(
        &dir.join("comp/Widget.vyx"),
        "<template><li>a { b } c</li></template>\n",
    );
    write(&dir.join("app.vyrn"), APP);
    let out = vyrn()
        .arg("emit-gen")
        .arg(dir.join("app.vyrn"))
        .output()
        .expect("emit-gen");
    assert!(
        out.status.success(),
        "emit-gen failed:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let src = String::from_utf8_lossy(&out.stdout);
    assert!(src.contains("a { b } c"), "braces stay literal:\n{src}");
}

#[test]
fn audit_html_comment_in_template_is_stripped() {
    let dir = scratch("audit_htmlcomment");
    write(
        &dir.join("comp/Widget.vyx"),
        "<template><ul><!-- note --><li>x</li></ul></template>\n",
    );
    write(&dir.join("app.vyrn"), APP);
    let (ok, err) = run_app(&dir);
    assert!(ok, "an HTML comment must not break the template:\n{err}");
}

/// The template section is markup: a `"` in text is not a string start. Read as one,
/// it swallows the `</template>`.
#[test]
fn an_odd_double_quote_in_text_is_a_character() {
    let dir = scratch("oddquote");
    write(
        &dir.join("comp/Widget.vyx"),
        "<template>\n<li>a 6\" nail</li>\n</template>\n",
    );
    write(&dir.join("app.vyrn"), APP);
    let (ok, err) = run_app(&dir);
    assert!(
        ok,
        "an odd quote in text must not hide the template:\n{err}"
    );
    assert!(
        !err.contains("has no `<template>` section"),
        "the template is present:\n{err}"
    );
}

#[test]
fn a_single_quoted_attribute_may_hold_a_double_quote() {
    let dir = scratch("sqattr");
    write(
        &dir.join("comp/Widget.vyx"),
        "<template>\n<li title='2\"'>x</li>\n</template>\n",
    );
    write(&dir.join("app.vyrn"), APP);
    let (ok, err) = run_app(&dir);
    assert!(
        ok,
        "a single-quoted value holding a double quote must compile:\n{err}"
    );
}

#[test]
fn a_close_tag_inside_a_comment_does_not_truncate_the_template() {
    let dir = scratch("cmtclose");
    write(
        &dir.join("comp/Widget.vyx"),
        "<template>\n<ul><!-- </template> --><li>kept</li></ul>\n</template>\n",
    );
    write(&dir.join("app.vyrn"), APP);
    let (ok, err) = run_app(&dir);
    assert!(ok, "a commented close tag must close nothing:\n{err}");

    let out = vyrn()
        .arg("emit-gen")
        .arg(dir.join("app.vyrn"))
        .output()
        .expect("emit-gen");
    let src = String::from_utf8_lossy(&out.stdout);
    assert!(
        src.contains("kept"),
        "content past the comment survives:\n{src}"
    );
}

#[test]
fn a_nested_template_element_does_not_end_the_section() {
    let dir = scratch("nested");
    write(
        &dir.join("comp/Widget.vyx"),
        "<template>\n<ul><template><li>kept</li></template></ul>\n</template>\n",
    );
    write(&dir.join("app.vyrn"), APP);
    let (ok, err) = run_app(&dir);
    assert!(ok, "a nested template must not end the section:\n{err}");
}

#[test]
fn an_empty_template_is_found_not_missing() {
    let dir = scratch("empty");
    write(&dir.join("comp/Widget.vyx"), "<template></template>\n");
    write(&dir.join("app.vyrn"), APP);
    let (ok, err) = run_app(&dir);
    assert!(!ok, "an empty template has no root element");
    assert!(
        !err.contains("has no `<template>` section"),
        "the section was found, so the diagnostic is not 'no template':\n{err}"
    );
}

/// `<script>` bodies whose first `</script>` sits in a string or a comment. An import
/// and a `props` block follow each, so a scanner that reaches them saw past the decoy.
const DECOY_SCRIPTS: &[(&str, &str)] = &[
    ("string", "fn tag() -> String { return \"</script>\" }"),
    ("line_comment", "// </script>"),
    (
        "escaped_quote",
        "fn tag() -> String { return \"a\\\"</script>b\" }",
    ),
];

/// The tools read a `.vyx` through `std/vyx`'s own view (`vyrnSourceVyx`), so
/// `vyrn why` and the generator find one section boundary. A decoy `</script>`
/// must close neither.
#[test]
fn audit_hostile_sections_agree_with_the_generator() {
    for (tag, decoy) in DECOY_SCRIPTS {
        let dir = scratch(&format!("decoy_{tag}"));
        write(&dir.join("vyrn.json"), "{ \"main\": \"app.vyrn\" }\n");
        write(
            &dir.join("util.vyrn"),
            "export fn helper() -> String {\n    return \"h\"\n}\n",
        );
        write(
            &dir.join("comp/Widget.vyx"),
            &format!(
                "<script>\n{decoy}\nimport {{ helper }} from \"../util\"\nprops {{ n: Int64 }}\n\
                 </script>\n<template><li>{{{{ n }}}}{{{{ helper() }}}}</li></template>\n"
            ),
        );
        write(&dir.join("app.vyrn"), APP);

        // `std/vyx`'s answer: the props after the decoy became parameters.
        let gen = vyrn()
            .arg("emit-gen")
            .arg(dir.join("app.vyrn"))
            .output()
            .expect("emit-gen");
        assert!(
            gen.status.success(),
            "{tag}: the generator must compile the component:\n{}",
            String::from_utf8_lossy(&gen.stderr)
        );
        let src = String::from_utf8_lossy(&gen.stdout);
        assert!(
            src.contains("export fn widget(n: Int64) -> Html"),
            "{tag}: the generator truncated the section:\n{src}"
        );

        // The tools' answer: the import after the decoy is a project graph edge.
        let why = vyrn()
            .current_dir(&dir)
            .arg("why")
            .arg("util.vyrn")
            .output()
            .expect("why");
        let out = String::from_utf8_lossy(&why.stdout).replace('\\', "/");
        assert!(
            out.contains("comp/Widget.vyx -> util.vyrn"),
            "{tag}: `why` disagrees with the generator about the section:\n{out}"
        );
    }
}

/// A toy provider: a library `gen fn` of shape `(attrs, file, line, col)
/// -> Code` whose module exports `provide() -> Html`. A tag resolves against what a
/// `<script>` imports and becomes a nested generation. The provider reports an unknown
/// glyph at the anchor it is given.
const PROVIDER: &str = r##"import { parseJson } from "std/json/reader"
import { Json, JNull, JBool, JNum, JStr, JArr, JObj } from "std/json"
import { fieldsOf, fieldAt } from "std/json/decoder"
import { report, Severity, Error } from "std/generator/diagnostics"

fn attrOf(attrs: String, key: String) -> String {
    let j = match parseJson(attrs) {
        Ok(v) => v,
        Err(e) => JNull,
    }
    return match fieldAt(fieldsOf(j), key) {
        JStr(s) => s,
        JNull => "",
        JBool(b) => "",
        JNum(n) => "",
        JArr(a) => "",
        JObj(f) => "",
    }
}

export gen fn Glyph(attrs: String, file: String, line: Int64, col: Int64) -> Code {
    let glyph = attrOf(attrs, "name")
    let label = attrOf(attrs, "label")
    if glyph != "github" && glyph != "discord" {
        return report(Error, file, line, col, "no glyph `\{glyph}` here - nearest is `github`")
    }
    let body = if glyph == "github" { "M8 0 L16 8 L8 16 Z" } else { "M2 2 H14 V14 H2 Z" }
    return vyrn"""
        import { el, text, Attr, Html, A } from "std/html"
        export fn provide() -> Html {
            return el("svg", [A("aria-label", \{label})], [text(\{body})])
        }
        """
}
"##;

/// The app that prints the `Badge` view, so the spliced tree is observable.
const BADGE_APP: &str = "import { components } from \"std/vyx\"\n\
     import { badge } from components(\"./comp\")\n\
     import { toHtmlString } from \"std/html\"\n\
     fn main() -> Int64 { print(toHtmlString(badge())) return 0 }\nimport { print } from \"std/io\"\n";

/// A scratch project with the toy provider and one `Badge.vyx` template body.
fn provider_project(tag: &str, template: &str) -> PathBuf {
    let dir = scratch(tag);
    write(&dir.join("provider.vyrn"), PROVIDER);
    write(
        &dir.join("comp/Badge.vyx"),
        &format!(
            "<script>\nimport {{ Glyph }} from \"../provider\"\n</script>\n\n<template>\n{template}\n</template>\n"
        ),
    );
    write(&dir.join("app.vyrn"), BADGE_APP);
    dir
}

fn run_named(dir: &Path, app: &str) -> (bool, String) {
    let out = vyrn().arg("run").arg(dir.join(app)).output().expect("run");
    let combined =
        String::from_utf8_lossy(&out.stderr).to_string() + &String::from_utf8_lossy(&out.stdout);
    (out.status.success(), combined)
}

#[test]
fn a_provider_tag_generates_and_splices_its_html() {
    let dir = provider_project(
        "provgen",
        "<span class=\"badge\">\n    <Glyph name=\"github\" label=\"GitHub\"/>\n    <Glyph name=\"discord\" label=\"Discord\"/>\n</span>",
    );
    let (ok, out) = run_named(&dir, "app.vyrn");
    assert!(ok, "a provider tag must load and run:\n{out}");
    assert!(
        out.contains("<span class=\"badge\"><svg aria-label=\"GitHub\">M8 0 L16 8 L8 16 Z</svg><svg aria-label=\"Discord\">M2 2 H14 V14 H2 Z</svg></span>"),
        "the provider's trees are not spliced at the tags:\n{out}"
    );

    // One nested generator import per tag: its static attributes as one JSON
    // constant, its file and line as the anchor, and a `provide()` call in its place.
    let gen = vyrn()
        .arg("emit-gen")
        .arg(dir.join("app.vyrn"))
        .output()
        .expect("emit-gen");
    let src = String::from_utf8_lossy(&gen.stdout);
    assert!(
        src.contains(
            "from Glyph(\"{\\\"name\\\":\\\"github\\\",\\\"label\\\":\\\"GitHub\\\"}\", \"./comp/Badge.vyx\", 7, 1)"
        ),
        "the emitted provider import:\n{src}"
    );
    assert_eq!(
        src.matches("import * as vyxp").count(),
        2,
        "one generation per tag:\n{src}"
    );
    assert_eq!(
        src.matches(".provide())").count(),
        2,
        "the conventional entry point is called at each tag:\n{src}"
    );
}

#[test]
fn a_provider_diagnostic_lands_on_the_tag() {
    let dir = provider_project(
        "provtypo",
        "<span class=\"badge\">\n    <Glyph name=\"githup\" label=\"GitHub\"/>\n</span>",
    );
    let (ok, err) = run_named(&dir, "app.vyrn");
    assert!(!ok, "an unknown glyph must fail the load");
    // The provider never reads the `.vyx`; the anchor reaches it as arguments.
    assert!(
        err.contains("Badge.vyx:7:1: no glyph `githup` here - nearest is `github`"),
        "the provider's report is not anchored at the tag:\n{err}"
    );
}

/// One tag takes a different path than two. It keeps the entry point off the unreserved
/// surface builtins: named `render`, a lone tag fails the build, because
/// builtin shadowing is decided across the whole program.
#[test]
fn one_provider_tag_alone_in_a_page_builds() {
    let dir = provider_project(
        "provsolo",
        "<span class=\"badge\"><Glyph name=\"github\" label=\"GitHub\"/></span>",
    );
    let (ok, out) = run_named(&dir, "app.vyrn");
    assert!(
        ok,
        "a page with exactly one provider tag must build:\n{out}"
    );
    assert!(
        out.contains(
            "<span class=\"badge\"><svg aria-label=\"GitHub\">M8 0 L16 8 L8 16 Z</svg></span>"
        ),
        "the lone provider's tree is not spliced at the tag:\n{out}"
    );
}

#[test]
fn a_bound_attribute_on_a_provider_tag_is_refused() {
    let dir = provider_project(
        "provdyn",
        "<span class=\"badge\">\n    <Glyph :name=\"which\" label=\"GitHub\"/>\n</span>",
    );
    let (ok, err) = run_named(&dir, "app.vyrn");
    assert!(!ok, "a bound attribute on a provider tag must fail");
    assert!(
        err.contains("Badge.vyx:7:1: `<Glyph>` is a generation-time provider, and `:name` binds an expression"),
        "the structural refusal:\n{err}"
    );
    assert!(
        err.contains("a provider's attributes become constant arguments to a generator, so write `name=\"\u{2026}\"` as a static attribute, or wrap `<Glyph>` in a sibling `.vyx` component that computes it"),
        "the refusal says what to do instead:\n{err}"
    );
}

#[test]
fn an_event_and_children_on_a_provider_tag_are_refused() {
    let dir = provider_project(
        "provevt",
        "<span class=\"badge\">\n    <Glyph name=\"github\" @click=\"go\"/>\n</span>",
    );
    let (ok, err) = run_named(&dir, "app.vyrn");
    assert!(!ok, "an event on a provider tag must fail");
    assert!(
        err.contains("`<Glyph>` is a generation-time provider, and `@click` binds a handler \u{2014} a provider's attributes become constant arguments to a generator, so a provider tag takes static attributes only"),
        "the event refusal:\n{err}"
    );

    let dir = provider_project(
        "provkids",
        "<span class=\"badge\">\n    <Glyph name=\"github\">hi</Glyph>\n</span>",
    );
    let (ok, err) = run_named(&dir, "app.vyrn");
    assert!(!ok, "children on a provider tag must fail");
    assert!(
        err.contains("`<Glyph>` is given children, and it is a generation-time provider \u{2014} a provider's tree comes from its attributes alone, so it takes none"),
        "the children refusal:\n{err}"
    );
}

#[test]
fn an_unresolved_tag_says_what_the_two_resolution_paths_are() {
    let dir = provider_project(
        "provmiss",
        "<span class=\"badge\">\n    <Glyf name=\"github\"/>\n</span>",
    );
    let (ok, err) = run_named(&dir, "app.vyrn");
    assert!(!ok, "a tag naming neither path must fail");
    assert!(
        err.contains("`<Glyf>` names no component \u{2014} a component is a `.vyx` file in the same directory, or a generation-time provider a `<script>` imports"),
        "the tag-miss message:\n{err}"
    );
}

#[test]
fn each_provider_tag_gets_its_own_minted_namespace() {
    let dir = provider_project(
        "provns",
        "<span class=\"badge\">\n    <Glyph name=\"github\" label=\"GitHub\"/>\n    <Dot/>\n    <Glyph name=\"discord\" label=\"Discord\"/>\n</span>",
    );
    // `Other.vyx` imports nothing: the import namespace is flat across the set, so
    // its tag resolves through `Badge.vyx`'s import.
    write(
        &dir.join("comp/Dot.vyx"),
        "<template><i class=\"dot\">.</i></template>\n",
    );
    write(
        &dir.join("comp/Other.vyx"),
        "<template><b><Glyph name=\"github\" label=\"Sib\"/></b></template>\n",
    );
    let (ok, out) = run_named(&dir, "app.vyrn");
    assert!(
        ok,
        "provider tags beside a sibling component must run:\n{out}"
    );
    assert!(
        out.contains("<svg aria-label=\"GitHub\">M8 0 L16 8 L8 16 Z</svg><i class=\"dot\">.</i><svg aria-label=\"Discord\">"),
        "the sibling component and the two providers interleave:\n{out}"
    );

    let gen = vyrn()
        .arg("emit-gen")
        .arg(dir.join("app.vyrn"))
        .output()
        .expect("emit-gen");
    let src = String::from_utf8_lossy(&gen.stdout);
    let mut aliases: Vec<&str> = src
        .lines()
        .filter(|l| l.starts_with("import * as vyxp"))
        .map(|l| l.split_whitespace().nth(3).unwrap())
        .collect();
    let total = aliases.len();
    aliases.sort();
    aliases.dedup();
    assert_eq!(total, 3, "one generation per tag, three tags:\n{src}");
    assert_eq!(
        aliases.len(),
        3,
        "two tags shared one minted namespace:\n{src}"
    );
    // Minted, never the author's alias `Glyph`.
    assert!(
        aliases.iter().all(|a| a.starts_with("vyxp_")),
        "an alias is not minted: {aliases:?}"
    );
}

#[test]
fn an_unchanged_rebuild_regenerates_no_provider() {
    let dir = provider_project(
        "provcache",
        "<span class=\"badge\">\n    <Glyph name=\"github\" label=\"GitHub\"/>\n    <Glyph name=\"discord\" label=\"Discord\"/>\n</span>",
    );
    // This test's OWN cache directory, so the count is not somebody else's work.
    let cache = dir.join("gen-cache");
    let build = || -> String {
        let out = Command::new(env!("CARGO_BIN_EXE_vyrn"))
            .env("VYRN_GEN_CACHE_DIR", &cache)
            .arg("run")
            .arg(dir.join("app.vyrn"))
            .output()
            .expect("run");
        assert!(
            out.status.success(),
            "cached build failed:\n{}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).to_string()
    };
    // Each generation entry's name and mtime, so a rewrite shows. Files only: the
    // `wasm/` directory is the compiled engine's store, not a generation, the
    // build mark says when the build last ran, and an `interface-`, `rows-`,
    // `closed-` or `proof-` entry is a std module's interface, rows or closed
    // functions, or a proof's answer. `pack-` holds the interfaces once more.
    let stamp = |cache: &Path| -> Vec<(String, std::time::SystemTime)> {
        let mut v: Vec<_> = std::fs::read_dir(common::build_cache(cache))
            .unwrap()
            .filter(|e| {
                e.as_ref().is_ok_and(|e| {
                    let name = e.file_name().to_string_lossy().to_string();
                    e.file_type().is_ok_and(|t| t.is_file())
                        && name != vyrn_frontend::manifest::BUILD_MARK
                        && !name.starts_with("interface-")
                        && !name.starts_with("rows-")
                        && !name.starts_with("closed-")
                        && !name.starts_with("proof-")
                        && !name.starts_with("pack-")
                })
            })
            .map(|e| {
                let e = e.unwrap();
                (
                    e.file_name().to_string_lossy().to_string(),
                    e.metadata().unwrap().modified().unwrap(),
                )
            })
            .collect();
        v.sort();
        v
    };

    let first = build();
    let after_first = stamp(&cache);
    assert_eq!(
        after_first.len(),
        9,
        "one entry for the template, one per tag, std/vyx's grammar and catalogue, the message grammar the catalogue reads, and std/html/specification's file, its decoder and its names: {after_first:?}"
    );
    let second = build();
    assert_eq!(first, second, "the cached rebuild rendered differently");
    assert_eq!(
        after_first,
        stamp(&cache),
        "an unchanged rebuild rewrote a cache entry"
    );

    // The provider's source is one of its generation's inputs; the template's
    // output, one import line, does not change.
    write(
        &dir.join("provider.vyrn"),
        &PROVIDER.replace("M8 0 L16 8 L8 16 Z", "M9 9 L1 1 Z"),
    );
    let third = build();
    assert!(
        third.contains("M9 9 L1 1 Z"),
        "editing the provider was a stale cache hit:\n{third}"
    );
}

/// The only bare capitalized string literals (the shape of a component tag) that
/// `std/vyx.vyrn` may hold outside its `test` blocks. A built-in component needs its
/// name as such a literal, so it would have to declare itself here; components are
/// libraries.
///
/// `Params`, `PageError` and `UiClientData` are type spellings in generated code.
/// The other `Ui*` names are the stems `std/web/pages` gives the component it compiles a
/// route file into.
const ALLOWED_CAPITALIZED_LITERALS: &[&str] = &[
    // Rules of `vyrn.syntax` that `vyrnModule` names.
    "DeclName",
    "Export",
    "FnDecl",
    "Import",
    "ImportName",
    "Params",
    "Ret",
    "SkimBody",
    "Source",
    "Type",
    // Type spellings the generated module writes, and the name a script gives the
    // type of its `state` block.
    "State",
    "Attr",
    "Data",
    "Html",
    "PageError",
    "Params",
    "UiClientData",
    "UiErrorBody",
    "UiLayoutBody",
    "UiPageBody",
    // The kind of an event that carries nothing, from `std/html/specification.json`.
    "Plain",
    // The type of a layout's `path`.
    "String",
];

#[test]
fn std_vyx_names_no_component() {
    let src = std::fs::read_to_string(repo_file("std/vyx.vyrn")).unwrap();
    // The `test` blocks are fixtures that name components because they compile them.
    let cut = src
        .lines()
        .position(|l| l.starts_with("test \""))
        .expect("std/vyx.vyrn has test blocks");
    let code = src.lines().take(cut).collect::<Vec<_>>().join("\n");

    // Every string literal in the code region, skipping `//` comment lines.
    let cs: Vec<char> = code.chars().collect();
    let mut literals: Vec<String> = Vec::new();
    let mut i = 0;
    while i < cs.len() {
        if cs[i] == '"' {
            let mut j = i + 1;
            let mut buf = String::new();
            while j < cs.len() {
                if cs[j] == '\\' {
                    j += 2;
                    // An escape cannot be part of a bare identifier; a placeholder
                    // keeps the literal from matching by accident.
                    buf.push('\u{0}');
                    continue;
                }
                if cs[j] == '"' {
                    break;
                }
                buf.push(cs[j]);
                j += 1;
            }
            literals.push(buf);
            i = j + 1;
            continue;
        }
        if cs[i] == '/' && i + 1 < cs.len() && cs[i + 1] == '/' {
            while i < cs.len() && cs[i] != '\n' {
                i += 1;
            }
            continue;
        }
        i += 1;
    }

    let tag_shaped = |s: &str| {
        let mut it = s.chars();
        matches!(it.next(), Some(c) if c.is_ascii_uppercase())
            && it.all(|c| c.is_ascii_alphanumeric())
    };
    let mut offenders: Vec<&str> = literals
        .iter()
        .map(|s| s.as_str())
        .filter(|s| tag_shaped(s) && !ALLOWED_CAPITALIZED_LITERALS.contains(s))
        .collect();
    offenders.sort();
    offenders.dedup();
    assert!(
        offenders.is_empty(),
        "std/vyx.vyrn names a component: {offenders:?} - a component is a library. \
         If one of these is a type spelling or a synthetic stem, add it \
         to ALLOWED_CAPITALIZED_LITERALS with the reason."
    );
}

/// `std/vyx` cannot check a provider's shape: a generator reads only under its own
/// constant path arguments, and a template's provider is never one. The
/// emitted import carries the tag's position, so the loader's diagnostic lands on
/// the tag.
#[test]
fn a_provider_that_is_not_a_generator_fails_at_the_tag() {
    let dir = provider_project(
        "provshape",
        "<span class=\"badge\">\n    <Glyph name=\"github\"/>\n</span>",
    );
    // A plain `fn` where the protocol wants a `gen fn`.
    write(
        &dir.join("provider.vyrn"),
        "import { el, text, Html } from \"std/html\"\n\
         export fn Glyph(a: String) -> Html { return el(\"i\", [], [text(a)]) }\n",
    );
    let (ok, err) = run_named(&dir, "app.vyrn");
    assert!(!ok, "a non-generator provider must fail the load");
    assert!(
        err.contains("Badge.vyx:7:1: `Glyph` is not an imported `gen fn`"),
        "the loader's own diagnostic lands on the tag:\n{err}"
    );

    // The same for a `gen fn` of the wrong arity.
    write(
        &dir.join("provider.vyrn"),
        "export gen fn Glyph(a: String) -> Code { return vyrn\"\" }\n",
    );
    let (ok, err) = run_named(&dir, "app.vyrn");
    assert!(!ok, "a wrong-arity provider must fail the load");
    assert!(
        err.contains("Badge.vyx:7:1: generator `Glyph` takes 1 argument(s), got 4"),
        "the arity diagnostic lands on the tag:\n{err}"
    );
}

/// The two `vyrn` blocks of the `vyxParseTemplate` doc, a generator and a
/// program over it, build and print the outline the doc names.
#[test]
fn the_vyx_parse_template_doc_example_runs() {
    let std_vyx = std::fs::read_to_string(repo_file("std/vyx.vyrn")).unwrap();
    let decl = std_vyx
        .find("export gen fn vyxParseTemplate(")
        .expect("vyxParseTemplate is declared");
    let doc_start = std_vyx[..decl]
        .trim_end_matches('\n')
        .rfind("\n\n")
        .unwrap();
    let mut blocks: Vec<String> = Vec::new();
    let mut open: Option<String> = None;
    for line in std_vyx[doc_start..decl].lines() {
        let text = line.strip_prefix("///").unwrap_or("");
        let text = text.strip_prefix(' ').unwrap_or(text);
        match (text, &mut open) {
            ("```vyrn", None) => open = Some(String::new()),
            ("```", Some(_)) => blocks.extend(open.take()),
            (t, Some(body)) => body.push_str(&format!("{t}\n")),
            _ => {}
        }
    }
    let [generator, program] = blocks.as_slice() else {
        panic!("the doc holds {} vyrn blocks, not 2", blocks.len());
    };
    let dir = scratch("parsedoc");
    write(&dir.join("outline.vyrn"), generator);
    write(&dir.join("main.vyrn"), program);
    let out = vyrn()
        .arg("run")
        .arg(dir.join("main.vyrn"))
        .output()
        .expect("run");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    // The outline ends each line, and `print` adds one.
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "ul:11\nli:18 :class\n\n"
    );
}

/// A `<script>` import is copied with its `import` keyword, so it is judged as
/// the `.vyx` that wrote it: `runQuery`, exported to `std/web/pages` and `std/vyx`
/// only, is refused there, naming the file and line.
#[test]
fn a_script_import_is_judged_as_its_vyx() {
    let dir = scratch("judged");
    write(
        &dir.join("comp/Widget.vyx"),
        "<script>\nimport { runQuery, Query } from \"std/web/pages\"\nprops { label: String }\n\nfn peek(q: Query<String>) -> String {\n    return runQuery(q)\n}\n</script>\n<template>\n<p>{{ label }}</p>\n</template>\n",
    );
    write(&dir.join("app.vyrn"), APP);
    let (ok, err) = run_app(&dir);
    assert!(!ok, "the copied import must be refused:\n{err}");
    assert!(
        err.contains(
            "`runQuery` is exported from `std/web/pages` only to `std/web/pages`, `std/vyx`"
        ),
        "{err}"
    );
    assert!(
        err.contains("Widget.vyx:2:0: `runQuery` is exported"),
        "{err}"
    );
}

/// The app that prints the components' sheet and `widget()`.
const STYLED_APP: &str = "import { components } from \"std/vyx\"\n\
     import { toHtmlString } from \"std/html\"\n\
     import { widget, vyxCss } from components(\"./comp\")\n\
     fn main() -> Int64 {\n\
     print(String.join(vyxCss(), \"\"))\n\
     print(toHtmlString(widget()))\n\
     return 0\n\
     }\nimport { print } from \"std/io\"\n";

#[test]
fn a_style_block_scopes_its_rules_and_its_elements() {
    let dir = scratch("styled");
    write(
        &dir.join("comp/Widget.vyx"),
        "<template>\n<div class=\"card\"><Inner/><Plain/></div>\n</template>\n\
         <style>\n.card { color: red; }\n.card :global(.x) { color: blue; }\n\
         h1, .card > p::before { content: \"{\"; }\n:global(body) { margin: 0; }\n\
         @keyframes spin { from { opacity: 0; } }\n\
         @media (min-width: 1px) { .card:hover { color: green; } }\n</style>\n",
    );
    write(
        &dir.join("comp/Inner.vyx"),
        "<template>\n<p class=\"in\">x</p>\n</template>\n<style>\n.in { color: gray; }\n</style>\n",
    );
    write(
        &dir.join("comp/Plain.vyx"),
        "<template>\n<b class=\"plain\"><i>y</i></b>\n</template>\n",
    );
    write(&dir.join("app.vyrn"), STYLED_APP);
    let (ok, out) = run_app(&dir);
    assert!(ok, "the styled app must run:\n{out}");
    // 8 hex digits of the FNV-1a hash of `comp/Widget.vyx` and `comp/Inner.vyx`.
    let (w, i) = ("data-v-00047b99", "data-v-d9e2dae9");
    for rule in [
        format!("/* comp/Inner.vyx */\n.in[{i}] {{ color: gray; }}"),
        format!("/* comp/Widget.vyx */\n.card[{w}] {{ color: red; }}"),
        format!(".card[{w}] .x {{ color: blue; }}"),
        format!("h1[{w}], .card > p[{w}]::before {{ content: \"{{\"; }}"),
        "body { margin: 0; }".to_string(),
        "@keyframes spin { from { opacity: 0; } }".to_string(),
        format!("@media (min-width: 1px) {{\n.card[{w}]:hover {{ color: green; }}\n}}"),
    ] {
        assert!(out.contains(&rule), "missing `{rule}`:\n{out}");
    }
    // A child's root carries its own scope and the parent's; nothing inside a
    // child carries the parent's.
    assert!(
        out.contains(&format!(
            "<div class=\"card\" {w}=\"\"><p class=\"in\" {i}=\"\" {w}=\"\">x</p><b class=\"plain\" {w}=\"\"><i>y</i></b></div>"
        )),
        "{out}"
    );
}

#[test]
fn a_css_syntax_error_is_refused_at_its_line_and_column() {
    for (css, at, says) in [
        (
            "  .card { color: red;\n",
            "Widget.vyx:5:9",
            "is never closed",
        ),
        (".a { b: c; }\n}\n", "Widget.vyx:6:1", "belongs to no rule"),
        (
            ".a { b: c; }\ncolor: red;\n",
            "Widget.vyx:6:11",
            "expected to hold \"{\" here",
        ),
        (
            ".a { .b { c: d; } }\n",
            "Widget.vyx:5:9",
            "opens a block inside one",
        ),
    ] {
        let dir = scratch("csserr");
        write(
            &dir.join("comp/Widget.vyx"),
            &format!(
                "<template>\n<div class=\"card\"></div>\n</template>\n<style>\n{css}</style>\n"
            ),
        );
        write(&dir.join("app.vyrn"), APP);
        let (ok, err) = run_app(&dir);
        assert!(!ok, "a CSS syntax error must fail the load:\n{err}");
        assert!(
            err.contains(at) && err.contains(says),
            "want {at} {says}:\n{err}"
        );
    }
}

#[test]
fn a_style_block_out_of_place_is_refused() {
    for (vyx, at, says) in [
        ("<style>\n.a { b: c; }\n</style>\n<template>\n<div></div>\n</template>\n", "Widget.vyx:1:1", "stands outside its place"),
        ("<template>\n<div></div>\n</template>\n<style>\n.a { b: c; }\n</style>\n<style>\n</style>\n", "Widget.vyx:7:1", "stands outside its place"),
        ("<template>\n<div></div>\n</template>\n<style>\n.a { content: \"x }\n", "Widget.vyx:4:1", "`<style>` section is never closed"),
    ] {
        let dir = scratch("stylepos");
        write(&dir.join("comp/Widget.vyx"), vyx);
        write(&dir.join("app.vyrn"), APP);
        let (ok, err) = run_app(&dir);
        assert!(!ok, "a misplaced style block must fail the load:\n{err}");
        assert!(err.contains(at) && err.contains(says), "want {at} {says}:\n{err}");
    }
}
/// `vyrn check` on `dir/app.vyrn`: whether it passed, and stdout then stderr.
fn check_app(dir: &Path) -> (bool, String) {
    let out = vyrn()
        .arg("check")
        .arg(dir.join("app.vyrn"))
        .output()
        .expect("check");
    let text =
        String::from_utf8_lossy(&out.stdout).to_string() + &String::from_utf8_lossy(&out.stderr);
    (out.status.success(), text)
}

/// A component with a style block is warned of a class no source defines and of a
/// local rule its template never names. A layout's linked sheet and a manifest
/// glob define classes; a component with no block is never warned.
#[test]
fn a_style_block_warns_of_undefined_classes_and_unused_rules() {
    let dir = scratch("classwarn");
    write(
        &dir.join("vyrn.json"),
        "{ \"name\": \"w\", \"stylesheets\": [\"css/*.css\"] }\n",
    );
    write(&dir.join("css/extra.css"), ".globbed { a: b; }\n");
    write(&dir.join("public/app.css"), ".linked { a: b; }\n");
    write(
        &dir.join("routes/layout.vyx"),
        "<script>\nimport { Head, stylesheet } from \"std/web/pages\"\nexport fn head() -> Head {\n    return Head { title: None, root: [], nodes: [stylesheet(\"/app.css\")] }\n}\n</script>\n<template>\n<div><slot/></div>\n</template>\n",
    );
    write(
        &dir.join("comp/Widget.vyx"),
        "<template>\n<p class=\"used linked globbed missing\n  \u{e9}t\u{e9} gone\"><b :class='\"lit\"'>x</b></p>\n</template>\n\
         <style>\n.used { a: b; }\n.lit { a: b; }\n.spare { a: b; }\n.used :global(.child) { a: b; }\n</style>\n",
    );
    write(
        &dir.join("comp/Bare.vyx"),
        "<template>\n<p class=\"nowhere\">x</p>\n</template>\n",
    );
    write(
        &dir.join("comp/Dyn.vyx"),
        "<script>\nfn pick() -> String {\n    return \"spare2\"\n}\n</script>\n\
         <template>\n<p :class=\"pick()\">x</p>\n</template>\n<style>\n.spare2 { a: b; }\n</style>\n",
    );
    write(&dir.join("app.vyrn"), APP);
    let (ok, out) = check_app(&dir);
    assert!(ok, "warnings do not fail the check:\n{out}");
    assert!(
        out.contains("Widget.vyx:2:31: warning: no stylesheet defines the class `missing`"),
        "{out}"
    );
    // A word is found at its own line, and its column counts characters.
    assert!(
        out.contains("Widget.vyx:3:7: warning: no stylesheet defines the class `gone`"),
        "{out}"
    );
    assert!(
        out.contains("Widget.vyx:8:1: warning: the rule for `.spare` styles nothing"),
        "{out}"
    );
    assert_eq!(out.matches("warning:").count(), 4, "{out}");
}

/// A project of `<Btn>` and a page that calls it with `call` as its whole markup.
fn button_project(tag: &str, call: &str) -> PathBuf {
    let dir = scratch(tag);
    write(
        &dir.join("size.vyrn"),
        r#"import { AttrText } from "std/html/attributes"

export type Small = {} export type Medium = {} export type Size = Small | Medium

impl AttrText for Size {
    fn attrText(self) -> Option<String> {
        return match self {
            Small => Some("sm"),
            Medium => None,
        }
    }
}
"#,
    );
    write(
        &dir.join("c/Btn.vyx"),
        r#"<script>
import { Size, Medium } from "../size"

props {
    size: Size = Medium,
    label: Option<String> = None,
    sep: String = ", = }",
    disabled: Bool = false,
    kind: String,
}
</script>
<template><button class="btn" :data-size="size" :title="label" :disabled="disabled">{{ kind }}{{ sep }}<slot/></button></template>
"#,
    );
    write(
        &dir.join("c/Page.vyx"),
        &format!("<script>import {{ Small }} from \"../size\"\nprops {{ here: Bool }}\n</script>\n<template>\n{call}\n</template>\n"),
    );
    write(
        &dir.join("app.vyrn"),
        r#"import { components } from "std/vyx"
import { page } from components("./c")
import { toHtmlString } from "std/html"
import { print } from "std/io"

fn main() -> Int64 {
    print(toHtmlString(page(true)))
    return 0
}
"#,
    );
    dir
}

#[test]
fn a_prop_left_out_takes_its_default_and_an_empty_attribute_is_left_out() {
    let dir = button_project("propdefault", "<Btn kind=\"a\">x</Btn>");
    let (ok, out) = run_app(&dir);
    assert!(ok, "{out}");
    assert_eq!(
        out.trim(),
        r#"<button class="btn">a, = }x</button>"#,
        "{out}"
    );
}

#[test]
fn a_tag_passes_its_class_events_and_hyphenated_attributes_to_the_root() {
    let dir = button_project(
        "passthrough",
        r#"<Btn kind="b" :size="Small" disabled class="wide" aria-pressed="true" :aria-current='if here { Some("page") } else { None }' @click="here.toString()"/>"#,
    );
    let (ok, out) = run_app(&dir);
    assert!(ok, "{out}");
    assert_eq!(
        out.trim(),
        r#"<button class="btn wide" data-size="sm" disabled="" aria-pressed="true" aria-current="page">b, = }</button>"#,
        "{out}"
    );
}

#[test]
fn a_misused_attribute_is_refused_at_its_tag() {
    for (tag, call, says) in [
        (
            "propunknown",
            r#"<Btn kind="a" szie="x"/>"#,
            "`<Btn>` has no prop `szie`",
        ),
        ("propmissing", "<Btn/>", "`<Btn>` is given no `kind`"),
        (
            "proptype",
            r#"<Btn kind="a" :disabled='"no"'/>"#,
            "argument 4 expects Bool, found String",
        ),
        (
            "flagtype",
            r#"<button :disabled='"false"'>x</button>"#,
            "expects Bool, found String",
        ),
        (
            "attrtype",
            "<b :title='1.5'>x</b>",
            "does not satisfy `AttrText`",
        ),
    ] {
        let dir = button_project(tag, call);
        let (ok, out) = run_app(&dir);
        assert!(!ok, "{call} compiled:\n{out}");
        assert!(out.contains(says), "{call}: {out}");
        assert!(out.contains("Page.vyx:5:"), "{call} is not placed: {out}");
    }
}

#[test]
fn a_page_parameter_takes_no_default() {
    let dir = scratch("paramdefault");
    write(
        &dir.join("routes/index.vyx"),
        "<script>\nparams { id: String = \"x\" }\n</script>\n<template><p>{{ params.id }}</p></template>\n",
    );
    write(
        &dir.join("app.vyrn"),
        "import { pages } from \"std/web/pages\"\nimport { route } from pages(\"./routes\")\n\nfn main() -> Int64 {\n    return 0\n}\n",
    );
    let (ok, out) = run_app(&dir);
    assert!(!ok, "a default in `params` compiled:\n{out}");
    assert!(out.contains("a `params` entry has a default"), "{out}");
}

/// A project of `<Card>`, `<Panel>` over it, and a page whose markup is `call`.
fn card_project(tag: &str, call: &str) -> PathBuf {
    let dir = button_project(tag, call);
    write(
        &dir.join("c/Card.vyx"),
        r#"<template><section><h1 v-if="slot_title.length > 0"><slot name="title"/></h1><slot/><p><slot name="foot"><i>none</i> left</slot></p></section></template>"#,
    );
    write(
        &dir.join("c/Panel.vyx"),
        r#"<template><Card class="panel"><slot name="title" slot="title"/><b><slot/></b></Card></template>"#,
    );
    dir
}

#[test]
fn a_named_slot_takes_the_children_that_name_it_and_else_its_fallback() {
    for (tag, call, html) in [
        (
            "slotnamed",
            r#"<Card><i slot="title">T</i>body<em v-for="i in [1, 2]" :key="i" slot="foot">{{ i }}</em></Card>"#,
            r#"<section><h1><i>T</i></h1>body<p><em data-key="1">1</em><em data-key="2">2</em></p></section>"#,
        ),
        (
            "slotfallback",
            "<Card>plain</Card>",
            "<section>plain<p><i>none</i> left</p></section>",
        ),
        (
            "slotforward",
            r#"<Panel><u v-if="here" slot="title">yes</u><s v-else slot="title">no</s> text</Panel>"#,
            r#"<section class="panel"><h1><u>yes</u></h1><b> text</b><p><i>none</i> left</p></section>"#,
        ),
    ] {
        let (ok, out) = run_app(&card_project(tag, call));
        assert!(ok, "{call}: {out}");
        assert_eq!(out.trim(), html, "{call}");
    }
}

#[test]
fn a_child_that_fills_no_slot_is_refused_in_its_file() {
    for (tag, call, says) in [
        (
            "slotunknown",
            r#"<Card><b slot="titel">x</b></Card>"#,
            "`<Card>` has no slot `titel`",
        ),
        (
            "slotsplit",
            r#"<Card><b v-if="here" slot="title">x</b><b v-else>y</b></Card>"#,
            "this branch fills another slot than its `v-if`",
        ),
        (
            "slotbound",
            r#"<Card><b :slot="here">x</b></Card>"#,
            "`slot` names the slot this fills",
        ),
    ] {
        let (ok, out) = run_app(&card_project(tag, call));
        assert!(!ok, "{call} compiled:\n{out}");
        assert!(
            out.contains(says) && out.contains("Page.vyx:5:"),
            "{call}: {out}"
        );
    }
}

/// An app that renders `<main>` with `call` in it, in two languages.
fn messages_project(tag: &str, call: &str) -> PathBuf {
    let dir = scratch(tag);
    write(
        &dir.join("locales/en.json"),
        r#"{"accept":"I accept {#terms}the <terms>{/terms} and {#privacy}the policy{/privacy}. {#icon/}","hello":"Hello {$who}, {$n :number} new"}"#,
    );
    write(
        &dir.join("locales/uk.json"),
        r#"{"accept":"{#icon/} {#privacy}Policy{/privacy}, {#terms}umovy{/terms}","hello":"Vitaju {$who}, {$n :number}"}"#,
    );
    write(&dir.join("c/Icon.vyx"), "<template><i>*</i></template>");
    write(
        &dir.join("c/Link.vyx"),
        "<script>\nprops { to: String, onPick: fn(String) }\n</script>\n<template><a :href=\"to\" @click=\"onPick(to)\"><Icon/> <slot/></a></template>",
    );
    write(
        &dir.join("c/Page.vyx"),
        &format!("<script>\nimport {{ i18n }} from \"std/i18n\"\nimport * as msg from i18n(\"../locales\")\nprops {{ n: Int64 }}\nfn seen(s: String) {{}}\n</script>\n<template>\n{call}\n</template>"),
    );
    write(
        &dir.join("app.vyrn"),
        r#"import { print } from "std/io"
import { toHtmlString } from "std/html"
import { components } from "std/vyx"
import { page } from components("./c")
import { i18n } from "std/i18n"
import { setLocale, Uk } from i18n("./locales")

fn main() -> Int64 {
    print(toHtmlString(page(1234)))
    setLocale(Uk)
    print(toHtmlString(page(5)))
    return 0
}
"#,
    );
    dir
}

/// A tag of a message is a child of its call, wherever a language puts it. The child's
/// own content, attributes and events stay, and the text goes after them or in the
/// component's slot.
#[test]
fn a_child_of_a_message_is_the_tag_it_names() {
    let call = r#"<main><msg.accept>
  <a slot="terms" href="/terms"><b>!</b></a>
  <Link slot="privacy" to="/p" @pick="seen(event)"></Link>
  <Icon slot="icon"/>
</msg.accept><msg.hello v-for="k in [1, 2]" :key="k" :n="n" who="Ada"/></main>"#;
    let (ok, out) = run_app(&messages_project("msgtags", call));
    assert!(ok, "{out}");
    let link = |text: &str| format!("<a href=\"/p\"><i>*</i> {text}</a>");
    let en = format!(
        "<main>I accept <a href=\"/terms\"><b>!</b>the &lt;terms&gt;</a> and {}. <i>*</i>{}</main>",
        link("the policy"),
        "Hello Ada, 1,234 new".repeat(2)
    );
    let uk = format!(
        "<main><i>*</i> {}, <a href=\"/terms\"><b>!</b>umovy</a>{}</main>",
        link("Policy"),
        "Vitaju Ada, 5".repeat(2)
    );
    assert_eq!(out.trim(), format!("{en}\n{uk}"));
}

/// The tag of a message takes the language as the function does, with children or without.
#[test]
fn a_message_in_a_template_takes_its_language() {
    let call = r#"<main><msg.hello :n="n" who="Ada"/>, <msg.hello :locale="msg.Uk" :n="n" who="Ada"/>, <msg.accept :locale="msg.Uk"><i slot="icon"/><a slot="terms"></a><b slot="privacy"></b></msg.accept></main>"#;
    let (ok, out) = run_app(&messages_project("msglocale", call));
    assert!(ok, "{out}");
    let uk = "<i></i> <b>Policy</b>, <a>umovy</a>";
    assert_eq!(
        out.trim(),
        format!("<main>Hello Ada, 1,234 new, Vitaju Ada, 1\u{a0}234, {uk}</main>\n<main>Vitaju Ada, 5, Vitaju Ada, 5, {uk}</main>")
    );
}

/// The messages lie outside the folder of components, which the checks may not read.
#[test]
fn the_checks_of_templates_read_no_folder_of_messages() {
    let call = r#"<p><msg.hello :n="n" who="Ada"/></p>"#;
    let dir = messages_project("msghints", call);
    write(
        &dir.join("app.vyrn"),
        "import { vyxHints } from \"std/vyx/hints\"\nimport * as _hints from vyxHints(\"./c\")\nfn main() -> Int64 { return 0 }\n",
    );
    let (ok, out) = run_app(&dir);
    assert!(ok, "{out}");
}

#[test]
fn a_call_of_a_message_is_refused_in_its_file() {
    let both = r#"<a slot="privacy"></a><i slot="icon"/>"#;
    for (tag, call, says) in [
        (
            "msgmissing",
            format!("<p><msg.accept>{both}</msg.accept></p>"),
            "the call of `accept` gives no `terms`",
        ),
        (
            "msgunknown",
            format!(r#"<p><msg.accept><a slot="trms"></a>{both}</msg.accept></p>"#),
            "`accept` has no parameter `trms`",
        ),
        (
            "msgslotlocale",
            format!(
                r#"<p><msg.accept><a slot="locale"></a><a slot="terms"></a>{both}</msg.accept></p>"#
            ),
            "`accept` argument 4 expects Locale, found fn(Array<Html>) -> Html",
        ),
        (
            "msgclosed",
            format!(r#"<p><msg.accept><a slot="terms"/>{both}</msg.accept></p>"#),
            "this lambda takes 0 parameter(s)",
        ),
        (
            "msgbranch",
            format!(r#"<p><msg.accept><a v-if="n > 1" slot="terms"></a>{both}</msg.accept></p>"#),
            "for `terms` has a `v-if` or a `v-for`",
        ),
        (
            "msgtext",
            format!("<p><msg.accept>{both} and</msg.accept></p>"),
            "each of its children names the argument it is",
        ),
        (
            "msgevent",
            r#"<p><msg.hello :n="n" who="x" @click="seen(event)"/></p>"#.to_string(),
            "`click` names none of its arguments",
        ),
        (
            "msgspace",
            r#"<p><mgs.hello :n="n" who="x"/></p>"#.to_string(),
            "unknown variable `mgs`",
        ),
        (
            "msgroot",
            r#"<msg.hello :n="n" who="x"/>"#.to_string(),
            "a component's view is exactly one element",
        ),
    ] {
        let (ok, out) = run_app(&messages_project(tag, &call));
        assert!(!ok, "{call} compiled:\n{out}");
        assert!(
            out.contains(says) && out.contains("Page.vyx:8:"),
            "{call}: {out}"
        );
    }
}

/// An app whose component calls `call`, with the shared folder `kit` beside it: `Tone`
/// calls its sibling `Mark`, and both folders declare `Local`.
fn kit_project(tag: &str, call: &str) -> PathBuf {
    let dir = scratch(tag);
    write(
        &dir.join("kit/Tone.vyx"),
        "<script>\nprops { tone: String = \"calm\" }\n</script>\n<template><p :data-tone=\"tone\"><Mark/><slot/></p></template>\n<style>\np { color: red }\n</style>\n",
    );
    write(&dir.join("kit/Mark.vyx"), "<template><i>*</i></template>");
    write(
        &dir.join("kit/Local.vyx"),
        "<template><b>kit</b></template>",
    );
    write(&dir.join("c/Local.vyx"), "<template><b>own</b></template>");
    write(
        &dir.join("c/Page.vyx"),
        &format!("<template>\n<main>{call}</main>\n</template>"),
    );
    write(
        &dir.join("app.vyrn"),
        r#"import { print } from "std/io"
import { toHtmlString } from "std/html"
import { components } from "std/vyx"
import { page, vyxCss } from components("./c", "./kit")

fn main() -> Int64 {
    print(toHtmlString(page()))
    for css in vyxCss() {
        print(css)
    }
    return 0
}
"#,
    );
    dir
}

#[test]
fn a_tag_no_own_file_answers_calls_the_kit_and_brings_its_styles() {
    let dir = kit_project(
        "kitcall",
        r#"<Tone>a</Tone><Tone tone="loud" class="big">b</Tone><Local/>"#,
    );
    let (ok, out) = run_app(&dir);
    assert!(ok, "{out}");
    let scope = out
        .split_once("<p data-tone=\"calm\" ")
        .and_then(|(_, rest)| rest.split_once("=\"\">"))
        .map(|(scope, _)| scope)
        .unwrap_or_else(|| panic!("no scoped default call: {out}"));
    let html = format!(
        r#"<main><p data-tone="calm" {scope}=""><i {scope}="">*</i>a</p><p data-tone="loud" {scope}="" class="big"><i {scope}="">*</i>b</p><b>own</b></main>"#
    );
    assert!(out.contains(&html), "{out}");
    assert_eq!(out.matches("/* kit/Tone.vyx */").count(), 1, "{out}");
}

/// The script line that imports the folder `kit` of [`kit_project`] as `base`.
const BASE: &str =
    "import { components } from \"std/vyx\"\nimport * as base from components(\"../kit\")";

#[test]
fn a_component_wraps_one_of_its_own_name_from_an_imported_folder() {
    let dir = kit_project("nswrap", "<Local/><Mark/>");
    write(
        &dir.join("c/Local.vyx"),
        &format!("<script>\n{BASE}\n</script>\n<template><base.Tone tone=\"loud\" class=\"big\"><base.Local/></base.Tone></template>"),
    );
    write(
        &dir.join("kit/Mark.vyx"),
        "<script>\nstate { n: Int64 = 7 }\nfn up(state: modify State) { state.n = 8 }\n</script>\n<template><i @click=\"up(state)\">{{ state.n }}</i></template>",
    );
    let (ok, out) = run_app(&dir);
    assert!(ok, "{out}");
    let (_, tone) = out.split_once("<p data-tone=\"loud\"").expect("no call");
    let (tone, after) = tone.split_once("</p>").expect("no end");
    assert!(
        tone.contains("class=\"big\"") && tone.ends_with(">7</i><b>kit</b>"),
        "{out}"
    );
    assert!(after.contains(">7</i>"), "{out}");
    assert_eq!(out.matches("color: red").count(), 2, "{out}");
}

#[test]
fn a_tag_with_a_namespace_is_checked_in_the_file_that_writes_it() {
    for (tag, call, says) in [
        (
            "nsnone",
            "<base.Nope/>",
            "`<base.Nope>` names no component \u{2014} `base` is a folder that holds `Nope.vyx`",
        ),
        (
            "nsalias",
            "<other.Tone/>",
            "`<other.Tone>` names no component",
        ),
        (
            "nsprop",
            r#"<base.Tone ton="x"/>"#,
            "`<base.Tone>` has no prop `ton`",
        ),
        (
            "nslower",
            "<base.tone/>",
            "`tone` expects 2 argument(s), got 0",
        ),
        ("nsclose", "<base.Tone>a</base.Mark>", "base.Mark"),
    ] {
        let dir = kit_project(tag, "");
        write(
            &dir.join("c/Page.vyx"),
            &format!("<script>\n{BASE}\n</script>\n<template>\n<main>{call}</main>\n</template>"),
        );
        let (ok, out) = run_app(&dir);
        assert!(!ok, "{call} compiled:\n{out}");
        assert!(
            out.contains(says) && out.contains("c/Page.vyx:6:"),
            "{call}: {out}"
        );
    }
}

/// The generator's arguments name no folder of std here, and std is readable to any.
#[test]
fn a_component_of_the_project_wraps_one_of_std() {
    let (ok, out) = kit_page(
        "nsstd",
        "./kit",
        "import { components } from \"std/vyx\"\nimport * as base from components(\"std/components\")",
        r#"<base.Dialog id="d" label="Terms">x</base.Dialog>"#,
    );
    assert!(ok, "{out}");
    assert!(
        out.contains(r#"<dialog id="d" closedby="any" aria-labelledby="d-label""#),
        "{out}"
    );
}

#[test]
fn a_generator_of_the_project_brings_a_stylesheet_only_when_asked() {
    let dir = kit_project("owngen", "");
    write(
        &dir.join("table.vyrn"),
        "export gen fn componentsTable(n: Int64) -> Code {\n    return vyrn\"export fn size() -> Int64 { return \\{n} }\"\n}\n",
    );
    write(
        &dir.join("c/Page.vyx"),
        "<script>\nimport { componentsTable } from \"../table\"\nimport { size } from componentsTable(3)\n</script>\n<template>\n<b>{{ size() }}</b>\n</template>",
    );
    let (ok, out) = run_app(&dir);
    assert!(ok && out.contains("<b>3</b>"), "{out}");
}

#[test]
fn a_kit_call_is_checked_in_the_file_that_writes_it() {
    for (tag, call, says) in [
        (
            "kitprop",
            r#"<Tone ton="x"/>"#,
            "`<Tone>` has no prop `ton`",
        ),
        ("kittype", r#"<Tone :tone="3"/>"#, "String"),
        ("kitnone", "<Nope/>", "`<Nope>` names no component"),
    ] {
        let (ok, out) = run_app(&kit_project(tag, call));
        assert!(!ok, "{call} compiled:\n{out}");
        assert!(
            out.contains(says) && out.contains("c/Page.vyx:2:"),
            "{call}: {out}"
        );
    }
}

#[test]
fn the_theme_in_a_kit_checks_the_classes_of_both_folders() {
    let dir = kit_project("kittheme", r#"<b class="p-3">x</b><Tone/>"#);
    write(
        &dir.join("kit/theme.json"),
        r#"{ "colors": {}, "spacing": { "2": "8px" }, "radius": {}, "breakpoints": {}, "variants": [], "safelist": [] }"#,
    );
    let (ok, out) = run_app(&dir);
    assert!(!ok, "an unknown class compiled:\n{out}");
    assert!(
        out.contains("c/Page.vyx:2:") && out.contains("does not satisfy `UtilityClasses`"),
        "{out}"
    );
    write(
        &dir.join("c/Page.vyx"),
        "<template>\n<main class=\"p-2\"><Tone/></main>\n</template>",
    );
    let (ok, out) = run_app(&dir);
    assert!(ok, "{out}");
}

/// The view `Page` with `template`, over the components std ships.
fn std_kit_page(tag: &str, script: &str, template: &str) -> (bool, String) {
    kit_page(tag, "std/components", script, template)
}

/// The view `Page` with `template`, over the components of `kit`.
fn kit_page(tag: &str, kit: &str, script: &str, template: &str) -> (bool, String) {
    let dir = kit_project(tag, "");
    write(
        &dir.join("c/Page.vyx"),
        &format!("<script>\n{script}\n</script>\n<template>\n<main>{template}</main>\n</template>"),
    );
    let app = std::fs::read_to_string(dir.join("app.vyrn")).unwrap();
    write(
        &dir.join("app.vyrn"),
        &app.replace("\"./kit\"", &format!("\"{kit}\"")),
    );
    run_app(&dir)
}

#[test]
fn a_styled_component_states_its_variants_and_serves_the_theme_once() {
    let (ok, out) = kit_page(
        "uikit",
        "std/uikit",
        "",
        r#"<Button color="error" size="sm">x</Button><Button href="/a">y</Button><Badge>z</Badge>"#,
    );
    assert!(ok, "{out}");
    for part in [
        r#"type="button" data-color="error" data-variant="solid" data-size="sm""#,
        r#"data-color="primary" data-variant="solid" data-size="md" href="/a""#,
        r#"data-color="primary" data-variant="soft""#,
    ] {
        assert!(out.contains(part), "no {part} in {out}");
    }
    assert_eq!(out.matches("[data-color=\"error\"] {").count(), 1, "{out}");
    let (ok, out) = kit_page(
        "uikitbad",
        "std/uikit",
        "",
        r#"<Button color="eror">x</Button>"#,
    );
    assert!(!ok, "an unknown colour compiled:\n{out}");
    assert!(
        out.contains("c/Page.vyx:5:") && out.contains("does not satisfy `Color`"),
        "{out}"
    );
}

#[test]
fn a_field_has_a_name_and_points_at_its_notes() {
    let (ok, out) = kit_page(
        "uikitfield",
        "std/uikit",
        "",
        r#"<Input label="Email" name="mail" kind="email" hint="h" error="e"/><Checkbox label="News" name="news" switch checked/>"#,
    );
    assert!(ok, "{out}");
    for part in [
        r#"<label class="label" for="mail""#,
        r#"id="mail" name="mail""#,
        r#"aria-invalid="true" aria-describedby="mail-error mail-hint""#,
        r#"class="note" id="mail-hint""#,
        r#"class="fault" id="mail-error""#,
        r#"role="switch" id="news" name="news" value="on" checked="""#,
    ] {
        assert!(out.contains(part), "no {part} in {out}");
    }
    for (tag, call, says) in [
        (
            "uikitunnamed",
            r#"<Input name="mail"/>"#,
            "`<Input>` is given no `label`",
        ),
        (
            "uikitkind",
            r#"<Input label="a" name="b" kind="emial"/>"#,
            "does not satisfy `FieldKind`",
        ),
        (
            "uikitdate",
            r#"<DateInput label="a" name="b" value="31.12.2026"/>"#,
            "does not satisfy `DateText`",
        ),
        (
            "uikitseconds",
            r#"<Toast id="a" label="b" :seconds="2"/>"#,
            "does not satisfy `ToastSeconds`",
        ),
        (
            "uikitcolor",
            r#"<ColorInput label="a" name="b" value="red"/>"#,
            "does not satisfy `ColorText`",
        ),
    ] {
        let (ok, out) = kit_page(tag, "std/uikit", "", call);
        assert!(!ok, "{call} compiled:\n{out}");
        assert!(
            out.contains(says) && out.contains("c/Page.vyx:5:"),
            "{call}: {out}"
        );
    }
}

#[test]
fn a_checkbox_stands_in_its_label_once() {
    let (ok, out) = kit_page(
        "uikitonce",
        "std/uikit",
        "",
        r#"<Checkbox label="News" name="news"/><Slider label="Volume" name="vol" :value="30"/>"#,
    );
    assert!(ok, "{out}");
    assert_eq!(out.matches(r#"id="news""#).count(), 1, "{out}");
    assert!(out.contains(r#"<label class="label" for="vol""#), "{out}");
    assert!(!out.contains(r#"for="news""#), "{out}");
}

#[test]
fn a_list_of_pages_or_steps_marks_the_current_one() {
    let (ok, out) = kit_page(
        "uikitlists",
        "std/uikit",
        "",
        r#"<Pagination :page="5" :count="9" href="/p/"/><Steps label="Buy" :steps='["Cart", "Pay"]' :current="1"/>"#,
    );
    assert!(ok, "{out}");
    for part in [
        r#"href="/p/5" aria-current="page""#,
        r#"data-state="done""#,
        r#"data-state="current" aria-current="step""#,
    ] {
        assert!(out.contains(part), "no {part} in {out}");
    }
    assert_eq!(
        out.matches("aria-current").count() - out.matches("[aria-current]").count(),
        2,
        "{out}"
    );
}

#[test]
fn a_table_names_itself_its_columns_and_its_rows() {
    let (ok, out) = kit_page(
        "uikittable",
        "std/uikit",
        "import { TableRow } from \"std/uikit\"",
        r#"<Table caption="Plans" :columns='["Plan", "Plan"]' :rows='[TableRow { id: "f", cells: ["Free", "1"] }]'/><Progress label="Up" :value="Some(140)"/><Avatar name="Ada Lovelace"/>"#,
    );
    assert!(ok, "{out}");
    for part in [
        r#"role="region" tabindex="0" aria-label="Plans""#,
        r#"<th scope="col""#,
        r#"<th scope="row""#,
        r#"<progress value="100" max="100""#,
        r#"role="img" aria-label="Ada Lovelace""#,
    ] {
        assert!(out.contains(part), "no {part} in {out}");
    }
    assert!(
        !out.contains(r#"data-key="Plan""#),
        "two columns of one key in {out}"
    );
}

#[test]
fn a_theme_whose_text_cannot_be_read_on_its_colour_is_refused() {
    let dir = kit_project("themecontrast", "");
    write(
        &dir.join("ui.json"),
        r##"{ "tokens": { "--p": "light-dark(#ffffff, #000000)" }, "axes": { "tone": { "default": "calm", "values": { "calm": { "--c": "#555555" }, "loud": { "--c": "#ffffff" } } } }, "contrast": [{ "text": "--c", "on": "--p", "over": "--p", "least": 4.5 }] }"##,
    );
    write(
        &dir.join("app.vyrn"),
        "import { Tone } from theme(\"./ui.json\")\nimport { theme } from \"std/theme\"\n\nfn main() -> Int64 {\n    return 0\n}\n",
    );
    let (ok, out) = run_app(&dir);
    assert!(!ok, "{out}");
    for part in [
        "tone calm, dark: #555555 on #000000 is 2.81 to 1, below 4.50",
        "tone loud, light: #ffffff on #ffffff is 1.00 to 1, below 4.50",
    ] {
        assert!(out.contains(part), "no {part} in {out}");
    }
}

#[test]
fn tabs_name_their_panes_in_the_servers_html() {
    let (ok, out) = std_kit_page(
        "stdtabs",
        "import { Tab } from \"std/components\"",
        r#"<Tabs label="System" :tabs='[Tab { id: "a", label: "A" }, Tab { id: "b", label: "B" }]' class="os"><TabPane id="a">1</TabPane><TabPane id="b">2</TabPane></Tabs>"#,
    );
    assert!(ok, "{out}");
    for part in [
        r##"<div class="os"><div role="tablist" aria-label="System"><a role="tab" id="a-tab" href="#a" aria-controls="a" aria-selected="true""##,
        r##"id="b-tab" href="#b" aria-controls="b" aria-selected="false""##,
        r#"role="tabpanel" tabindex="0" id="b" aria-labelledby="b-tab""#,
    ] {
        assert!(out.contains(part), "no {part} in {out}");
    }
    assert!(out.contains("/* std/components/TabPane.vyx */"), "{out}");
}

/// A page that marks up a tree with a leaf, and a section of a leaf with an icon.
fn tree_page(tag: &str, call: &str) -> String {
    let (ok, out) = std_kit_page(
        tag,
        r#"import { NavNode } from "std/components"
import { text, toMarkup } from "std/html"

fn leaf(l: String, here: Bool) -> NavNode {
    return NavNode { label: l.copy(), icon: None, href: "/" + l, current: here, open: false, children: [] }
}
fn nodes() -> Array<NavNode> {
    let icon = Some(toMarkup(text("*")))
    return [leaf("a", false), NavNode { label: "More", icon: icon, href: "/m", current: false, open: true, children: [leaf("b", true)] }]
}"#,
        call,
    );
    assert!(ok, "{out}");
    out
}

#[test]
fn a_navigation_tree_marks_the_page_and_folds_its_sections_or_not() {
    let icon = r#"<span><span aria-hidden="true" data-key="icon">*</span>More</span>"#;
    let list =
        r#"<ul><li data-key="/b"><a href="/b" aria-current="page"><span>b</span></a></li></ul>"#;
    let out = tree_page("treefold", r#"<NavTree :nodes="nodes()"/>"#);
    let folded = format!(r#"<details open=""><summary>{icon}</summary>{list}</details>"#);
    assert!(out.contains(&folded), "{out}");
    let out = tree_page("treeopen", r#"<NavTree :nodes="nodes()" :folds="false"/>"#);
    let open = format!(r#"<div role="group" aria-label="More">{icon}{list}</div>"#);
    assert!(out.contains(&open), "{out}");
}

#[test]
fn a_plain_module_builds_every_record_the_components_take() {
    let dir = scratch("kitrecords");
    write(
        &dir.join("app.vyrn"),
        r#"import { print } from "std/io"
import { Tab, NavLink, NavNode, Choice } from "std/components"

fn main() -> Int64 {
    let t = Tab { id: "a", label: "A" }
    let l = NavLink { label: "B", href: "/b" }
    let n = NavNode { label: "C", icon: None, href: "/c", current: false, open: false, children: [] }
    let c = Choice { value: "d", label: "D" }
    print(t.label + l.label + n.label + c.label)
    return 0
}
"#,
    );
    let (ok, out) = run_app(&dir);
    assert!(ok && out.trim() == "ABCD", "{out}");
}

#[test]
fn a_slot_in_a_loop_or_used_twice_renders_each_time() {
    let dir = button_project("slotagain", "<Rows><i>x</i><b slot=\"end\">y</b></Rows>");
    write(
        &dir.join("c/Rows.vyx"),
        r#"<template><ul><li v-for="n in [1, 2]" :key="n">{{ n }}<slot/></li><li><slot name="end"/><slot name="end"/></li></ul></template>"#,
    );
    let (ok, out) = run_app(&dir);
    assert!(ok, "{out}");
    assert_eq!(
        out.trim(),
        r#"<ul><li data-key="1">1<i>x</i></li><li data-key="2">2<i>x</i></li><li><b>y</b><b>y</b></li></ul>"#
    );
}

#[test]
fn a_slot_takes_a_v_if_and_refuses_what_it_would_drop() {
    let part = |tag: &str, slot: &str| {
        let dir = button_project(tag, "<Part><i>x</i></Part>");
        write(
            &dir.join("c/Part.vyx"),
            &format!("<script>\nprops {{ on: Bool = false }}\n</script>\n<template>\n<p>{slot}</p>\n</template>"),
        );
        run_app(&dir)
    };
    let (ok, out) = part(
        "slotif",
        r#"<b v-if="on">on</b><slot v-else/><slot v-if="on"/>"#,
    );
    assert!(ok && out.trim() == "<p><i>x</i></p>", "{out}");
    for (tag, attr) in [
        ("slotfor", r#"v-for="n in [1, 2]""#),
        ("slotclass", r#"class="a""#),
    ] {
        let (ok, out) = part(tag, &format!("<slot {attr}/>"));
        assert!(!ok, "{attr} compiled:\n{out}");
        assert!(
            out.contains("c/Part.vyx:5:") && out.contains("not `"),
            "{out}"
        );
    }
}

#[test]
fn a_root_with_an_else_is_the_branch_itself_and_takes_the_tags_attributes() {
    let dir = button_project(
        "rootif",
        r#"<main><Link href="/a" class="x" data-id="1">a</Link><Link>b</Link></main>"#,
    );
    write(
        &dir.join("c/Link.vyx"),
        r#"<script>
props { href: String = "" }
</script>
<template>
<a v-if='href != ""' :href="href"><slot/></a>
<b v-else><slot/></b>
</template>"#,
    );
    let (ok, out) = run_app(&dir);
    assert!(ok, "{out}");
    assert_eq!(
        out.trim(),
        r#"<main><a href="/a" class="x" data-id="1">a</a><b>b</b></main>"#
    );
}

#[test]
fn a_menu_and_a_dialog_name_what_they_open() {
    let (ok, out) = std_kit_page(
        "stdmenu",
        "",
        r#"<Menu id="m" label="Actions"><MenuItem href="/x">Open</MenuItem></Menu><DialogButton dialog="d">Find</DialogButton><Dialog id="d" label="Search">x</Dialog>"#,
    );
    assert!(ok, "{out}");
    for part in [
        r#"aria-haspopup="menu" popovertarget="m""#,
        r#"role="menu" popover="auto" id="m" aria-label="Actions""#,
        r#"<a role="menuitem" href="/x">Open</a>"#,
        r#"command="show-modal" aria-haspopup="dialog" commandfor="d">Find</button>"#,
        r#"<dialog id="d" closedby="any" aria-labelledby="d-label"><h2 id="d-label">Search</h2>"#,
    ] {
        assert!(out.contains(part), "no {part} in {out}");
    }
}

/// Each way a template writes a value escapes it, so none ends the `<noscript>` around it.
#[test]
fn a_value_in_a_template_cannot_end_its_noscript() {
    let dir = scratch("noscript");
    write(
        &dir.join("c/Photo.vyx"),
        r#"<script>
props { u: String }
</script>
<template><noscript><img alt="</noscript><b>" :title="u" :class="u" :id="u" /><i v-for="k in [u.copy()]" :key="k"></i></noscript></template>
"#,
    );
    write(&dir.join("vyrn.json"), "{}");
    write(
        &dir.join("app.vyrn"),
        r#"import { components } from "std/vyx"
import { print } from "std/io"
import { toHtmlString } from "std/html"
import { photo } from components("./c")
fn main() -> Int64 {
    print(toHtmlString(photo("</noscript><script>document.title = 'PWNED'</script>")))
    return 0
}
"#,
    );
    let (ok, out) = run_app(&dir);
    assert!(ok, "{out}");
    let u = "&lt;/noscript&gt;&lt;script&gt;document.title = 'PWNED'&lt;/script&gt;";
    assert_eq!(
        out.trim(),
        format!(
            r#"<noscript><img alt="&lt;/noscript&gt;&lt;b&gt;" title="{u}" class="{u}" id="{u}"><i data-key="{u}"></i></noscript>"#
        )
    );
}

/// What the component `source` renders, or what the compiler says of it.
fn html_of(tag: &str, source: &str) -> (bool, String) {
    let dir = scratch(tag);
    write(&dir.join("comp/Widget.vyx"), source);
    write(
        &dir.join("app.vyrn"),
        "import { components } from \"std/vyx\"\n\
         import { widget } from components(\"./comp\")\n\
         import { toHtmlString } from \"std/html\"\n\
         import { print } from \"std/io\"\n\
         fn main() -> Int64 {\n    print(toHtmlString(widget()))\n    return 0\n}\n",
    );
    run_app(&dir)
}

/// Each template renders the text a browser shows for the same HTML.
#[test]
fn the_space_between_words_reaches_the_page() {
    for (markup, html) in [
        ("<p>{{ 1 }}\n   {{ 2 }}</p>", "<p>1 2</p>"),
        ("<p>{{ 1 }}\n   <b>x</b>\n</p>", "<p>1 <b>x</b></p>"),
        (
            "<p>\n  <b>x</b>\n  <i>y</i>\n</p>",
            "<p><b>x</b><i>y</i></p>",
        ),
        (
            "<p>\n  <!-- c -->\n  <b>x</b>\n  <!-- c -->\n  <i>y</i>\n</p>",
            "<p><b>x</b><i>y</i></p>",
        ),
        (
            "<pre>\na {\n    <b>b</b>(1)\n}\n</pre>",
            "<pre>a {\n    <b>b</b>(1)\n}\n</pre>",
        ),
        ("<pre><i>a\n  b</i>\n</pre>", "<pre><i>a\n  b</i>\n</pre>"),
        (
            "<textarea> a\n  b</textarea>",
            "<textarea> a\n  b</textarea>",
        ),
    ] {
        let (ok, out) = html_of("space", &format!("<template>\n{markup}\n</template>\n"));
        assert!(ok, "{markup}:\n{out}");
        assert_eq!(out, format!("{html}\n"), "{markup}");
    }
}

/// A page keeps the first of two attributes of one name, so the second must join it or be
/// refused, and a directive that nothing reads is refused too.
#[test]
fn every_attribute_of_a_tag_counts_or_is_refused() {
    const SCRIPT: &str = "<script>\nfn c() -> String { return \"b\" }\n</script>\n";
    for (markup, says) in [
        (
            "<p class=\"a\" :class=\"c()\"></p>",
            "<p class=\"a b\"></p>",
        ),
        (
            "<div><p :class=\"c()\" id=\"i\" class=\"a\"></p></div>",
            "<div><p class=\"b a\" id=\"i\"></p></div>",
        ),
        (
            "<p\n href=\"/x\"\n :href=\"c()\"></p>",
            "Widget.vyx:8:1: `href` is given twice",
        ),
        (
            "<p class=\"a\" class=\"b\"></p>",
            "Widget.vyx:6:1: `class` is given twice",
        ),
        (
            "<input v-model=\"c()\"/>",
            "Widget.vyx:6:1: `v-model` is no directive",
        ),
    ] {
        let source = format!("{SCRIPT}\n<template>\n{markup}\n</template>\n");
        let (ok, out) = html_of("attrs", &source);
        assert_eq!(ok, says.starts_with('<'), "{markup}:\n{out}");
        assert!(out.contains(says), "{markup}:\n{out}");
    }
}

/// Text is escaped, so a page would show the letters of a reference to a character.
#[test]
fn a_reference_to_a_character_is_refused_where_it_stands() {
    for (markup, says) in [
        (
            "<p>a\n b&nbsp;c</p>",
            "Widget.vyx:3:3: `&nbsp;` would stand",
        ),
        (
            "<p title=\"a &#8212; b\"></p>",
            "Widget.vyx:2:13: `&#8212;` would",
        ),
        ("<p>{{ \"&nbsp;\" }}</p>", "<p>&amp;nbsp;</p>"),
        (
            "<p>a & b; c &d e; &; &#;</p>",
            "<p>a &amp; b; c &amp;d e; &amp;; &amp;#;</p>",
        ),
        ("<p :title='\"&lt;\"'></p>", "<p title=\"&amp;lt;\"></p>"),
    ] {
        let (ok, out) = html_of("ref", &format!("<template>\n{markup}\n</template>\n"));
        assert_eq!(ok, says.starts_with('<'), "{markup}:\n{out}");
        assert!(out.contains(says), "{markup}:\n{out}");
    }
}

/// A quote ends the text of an attribute. In code a backslash keeps one, as in Vyrn.
#[test]
fn a_backslash_in_the_text_of_an_attribute_is_a_backslash() {
    for (markup, says) in [
        (r#"<input value="C:\"/>"#, r#"<input value="C:\">"#),
        (
            r#"<p title='\' id="a\b">x</p>"#,
            r#"<p title="\" id="a\b">x</p>"#,
        ),
        (
            r#"<div><template title="\">a</template></div>"#,
            r#"<div><template title="\">a</template></div>"#,
        ),
        (
            r#"<p :title='"a \" > </template>"'>x</p>"#,
            r#"<p title="a &quot; &gt; &lt;/template&gt;">x</p>"#,
        ),
        (
            r#"<p title="say \"hi\"">x</p>"#,
            "Widget.vyx:2:1: an attribute name is expected here",
        ),
    ] {
        let (ok, out) = html_of("slash", &format!("<template>\n{markup}\n</template>\n"));
        assert_eq!(ok, says.starts_with('<'), "{markup}:\n{out}");
        assert!(out.contains(says), "{markup}:\n{out}");
    }
}

/// The module keeps a component beside names of its own. An author's name that could meet
/// one is refused where it stands, and any other works.
#[test]
fn the_names_of_a_component_meet_none_of_the_module() {
    let list = |v: &str| {
        format!(
            "<p @click=\"state.n = 1\"><b v-for=\"{v} in [7]\" :key=\"{v}\">{{{{ {v} }}}}</b></p>"
        )
    };
    for (script, markup, says) in [
        ("state { n: Int64 = 0 }", list("kr"), "<b data-key=\"7\">7</b>"),
        ("state { n: Int64 = 0 }", list("k"), "<b data-key=\"7\">7</b>"),
        (
            "state { n: Int64 = 0 }",
            list("state"),
            "Widget.vyx:5:35: a `v-for` names its item `state`",
        ),
        (
            "",
            list("fn"),
            "Widget.vyx:5:35: a `v-for` names its item `fn`, and `fn` is a word of the language",
        ),
        (
            "",
            list("vyxHtml"),
            "Widget.vyx:5:35: a `v-for` names its item `vyxHtml`, and a name that starts with `vyx`",
        ),
        (
            "props { children: String = \"\" }",
            "<p><slot/></p>".into(),
            "Widget.vyx:2:9: a `props` entry is named `children`, and the view calls what fills its slot",
        ),
        (
            "props { match: String = \"\" }",
            "<p></p>".into(),
            "Widget.vyx:2:9: a `props` entry is named `match`, and `match` is a word of the language",
        ),
    ] {
        let source = format!("<script>\n{script}\n</script>\n<template>\n{markup}\n</template>\n");
        let (ok, out) = html_of("names", &source);
        assert_eq!(ok, says.starts_with('<'), "{script} {markup}:\n{out}");
        assert!(out.contains(says), "{script} {markup}:\n{out}");
    }
    let dir = scratch("names");
    write(
        &dir.join("comp/Widget.vyx"),
        "<template><p></p></template>\n",
    );
    write(
        &dir.join("comp/Match.vyx"),
        "<template><p></p></template>\n",
    );
    write(&dir.join("app.vyrn"), APP);
    let (_, out) = run_app(&dir);
    let says =
        "the view of `Match.vyx` is a function `match`, and `match` is a word of the language";
    assert!(out.contains(says), "{out}");
}

/// Two rules of one weight, the later wins: the caller's class over the component's own.
#[test]
fn a_rule_of_the_caller_stands_after_those_of_the_component() {
    let dir = scratch("sheet");
    write(
        &dir.join("comp/kit/Btn.vyx"),
        "<template>\n<button class=\"b\"><slot/></button>\n</template>\n<style>\n.b { color: red; }\n</style>\n",
    );
    write(
        &dir.join("comp/Widget.vyx"),
        "<script>\nimport * as kit from components(\"./kit\")\nimport { components } from \"std/vyx\"\n</script>\n\
         <template>\n<p><kit.Btn class=\"wide\">x</kit.Btn></p>\n</template>\n<style>\n.wide { color: blue; }\n</style>\n",
    );
    write(
        &dir.join("app.vyrn"),
        "import { components } from \"std/vyx\"\n\
         import { vyxCss } from components(\"./comp\")\n\
         import { print } from \"std/io\"\n\
         fn main() -> Int64 {\n    print(String.join(vyxCss(), \"\"))\n    return 0\n}\n",
    );
    let (ok, out) = run_app(&dir);
    assert!(ok, "{out}");
    let at = |color: &str| {
        out.find(color)
            .unwrap_or_else(|| panic!("no {color}:\n{out}"))
    };
    assert!(at("blue") > at("red"), "{out}");
}
