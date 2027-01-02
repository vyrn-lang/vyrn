//! Tests for typed i18n, the `std/i18n` generator, through the `vyrn`
//! binary. Generation runs with the cache disabled so a stale entry never masks a
//! regression.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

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

static COUNTER: AtomicUsize = AtomicUsize::new(0);

/// A fresh scratch directory with an empty `locales/`.
fn scratch(tag: &str) -> PathBuf {
    let n = COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("vyrn_i18n_{tag}_{}_{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("locales")).unwrap();
    dir
}

fn write(path: &Path, body: &str) {
    std::fs::write(path, body).unwrap();
}

#[test]
fn emit_gen_shows_the_synthesized_translation_module() {
    let demo = repo_file("examples/i18ndemo.vyrn");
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

    // Module state is the generator sandbox's carve-out.
    assert!(
        src.contains("export type Locale = En | Uk"),
        "Locale enum:\n{src}"
    );
    assert!(
        src.contains("let mut currentLocale: Locale = En"),
        "module state:\n{src}"
    );
    assert!(
        src.contains("export fn setLocale(l: Locale)"),
        "setLocale:\n{src}"
    );

    assert!(
        src.contains("export type TransKey = String where value =~ \"(")
            && src.contains("home\\\\.title")
            && !src.contains("cart\\\\.items"),
        "TransKey finite regex:\n{src}"
    );

    assert!(
        src.contains("export type TStatusState = String where value =~ \"(active|paused)\""),
        "select arg type:\n{src}"
    );

    assert!(
        src.contains(
            "export fn tCartItems<T1: Figures>(count: T1, locale: Locale = locale()) -> String"
        ),
        "plural fn:\n{src}"
    );
    assert!(
        src.contains("export fn tGreeting(name: String, locale: Locale = locale()) -> String"),
        "string-arg fn:\n{src}"
    );
    assert!(
        src.contains("export fn tStatus(state: TStatusState, locale: Locale = locale()) -> String"),
        "select fn:\n{src}"
    );

    assert!(src.contains("/// Welcome"), "arg-less doc:\n{src}");
    assert!(
        src.contains(
            "/// .input {$count :number} .match $count one {{{$count} item}} * {{{$count} items}}"
        ),
        "plural doc:\n{src}"
    );

    // The rules of a language are those CLDR states.
    assert!(
        src.contains("(o.v == 0) && (o.i % 10 == 1) && !(o.i % 100 == 11)"),
        "uk one rule:\n{src}"
    );

    assert!(
        src.contains("export fn t(key: TransKey, locale: Locale = locale()) -> String"),
        "t():\n{src}"
    );

    // Every key also exports an un-prefixed alias for `import * as t`.
    assert!(
        src.contains(
            "export fn cartItems<T1: Figures>(count: T1, locale: Locale = locale()) -> String"
        ),
        "un-prefixed plural fn:\n{src}"
    );
    assert!(
        src.contains("export fn greeting(name: String, locale: Locale = locale()) -> String"),
        "un-prefixed string-arg fn:\n{src}"
    );
}

#[test]
fn namespace_access_reads_unprefixed_keys() {
    let dir = scratch("nsaccess");
    write(
        &dir.join("locales/en.json"),
        "{ \"app\": { \"title\": \"Paste Bin\" }, \"greeting\": \"Hi {$name}\" }",
    );
    write(
        &dir.join("app.vyrn"),
        "import { i18n } from \"std/i18n\"\n\
         import * as t from i18n(\"./locales\")\n\
         fn main() -> Int64 {\n\
         print(t.appTitle())\n\
         print(t.greeting(\"Bob\"))\n\
         return 0\n\
         }\nimport { print } from \"std/io\"\n",
    );
    let out = vyrn()
        .arg("run")
        .arg(dir.join("app.vyrn"))
        .output()
        .expect("run");
    let combined =
        String::from_utf8_lossy(&out.stdout).to_string() + &String::from_utf8_lossy(&out.stderr);
    assert!(
        out.status.success(),
        "namespace i18n access must run:\n{combined}"
    );
    assert!(
        combined.contains("Paste Bin"),
        "un-prefixed arg-less key:\n{combined}"
    );
    assert!(
        combined.contains("Hi Bob"),
        "un-prefixed arg key:\n{combined}"
    );
}

#[test]
fn drift_between_locales_is_a_readable_load_error() {
    let dir = scratch("drift");
    write(
        &dir.join("locales/en.json"),
        "{ \"home\": { \"title\": \"Hi\" }, \"bye\": \"Bye\" }",
    );
    write(
        &dir.join("locales/uk.json"),
        "{ \"home\": { \"title\": \"Pryvit\" }, \"extra\": \"X\" }",
    );
    write(
        &dir.join("app.vyrn"),
        "import { i18n } from \"std/i18n\"\n\
         import { t } from i18n(\"./locales\")\n\
         fn main() -> Int64 { return 0 }\n",
    );
    let out = vyrn()
        .arg("run")
        .arg(dir.join("app.vyrn"))
        .output()
        .expect("run");
    assert!(
        !out.status.success(),
        "a drifting locale pair must fail to load"
    );
    let err =
        String::from_utf8_lossy(&out.stderr).to_string() + &String::from_utf8_lossy(&out.stdout);
    assert!(
        err.contains("locale `uk` is missing key `bye`"),
        "missing-key drift:\n{err}"
    );
    assert!(
        err.contains("locale `uk` defines key `extra`"),
        "extra-key drift:\n{err}"
    );
}

#[test]
fn unsupported_value_fails_generation() {
    let dir = scratch("badvalue");
    write(&dir.join("locales/en.json"), "{ \"count\": 5 }");
    write(
        &dir.join("app.vyrn"),
        "import { i18n } from \"std/i18n\"\n\
         import { t } from i18n(\"./locales\")\n\
         fn main() -> Int64 { return 0 }\n",
    );
    let out = vyrn()
        .arg("run")
        .arg(dir.join("app.vyrn"))
        .output()
        .expect("run");
    assert!(
        !out.status.success(),
        "an unsupported value must fail to load"
    );
    let err =
        String::from_utf8_lossy(&out.stderr).to_string() + &String::from_utf8_lossy(&out.stdout);
    assert!(
        err.contains("locale `en` is not a usable locale file"),
        "parse-error diagnostic:\n{err}"
    );
}

#[test]
fn a_format_in_a_language_cldr_does_not_have_fails() {
    let dir = scratch("noplural");
    write(
        &dir.join("locales/xx.json"),
        "{ \"n\": \".input {$count :number} .match $count one {{{$count} x}} * {{{$count} xs}}\" }",
    );
    write(
        &dir.join("app.vyrn"),
        "import { i18n } from \"std/i18n\"\n\
         import { t } from i18n(\"./locales\")\n\
         fn main() -> Int64 { return 0 }\n",
    );
    let out = vyrn()
        .arg("run")
        .arg(dir.join("app.vyrn"))
        .output()
        .expect("run");
    assert!(
        !out.status.success(),
        "a plural in an unknown language must fail"
    );
    let err =
        String::from_utf8_lossy(&out.stderr).to_string() + &String::from_utf8_lossy(&out.stdout);
    assert!(
        err.contains(
            "key `n` formats `{$count}`, and Unicode CLDR has no formats for the locale `xx`"
        ),
        "unknown-language diagnostic:\n{err}"
    );
}

#[test]
fn a_lone_apostrophe_is_literal_and_keeps_the_placeholder() {
    let dir = scratch("apos");
    write(
        &dir.join("locales/en.json"),
        "{ \"greet\": \"It's {$name}!\" }",
    );
    write(
        &dir.join("app.vyrn"),
        "import { i18n } from \"std/i18n\"\n\
         import { tGreet } from i18n(\"./locales\")\n\
         fn main() -> Int64 { print(tGreet(\"Bob\")) return 0 }\nimport { print } from \"std/io\"\n",
    );
    let out = vyrn()
        .arg("run")
        .arg(dir.join("app.vyrn"))
        .output()
        .expect("run");
    assert!(
        out.status.success(),
        "apostrophe message must compile with the arg:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let sout = String::from_utf8_lossy(&out.stdout);
    assert!(
        sout.contains("It's Bob!"),
        "expected `It's Bob!`, got:\n{sout}"
    );
}

#[test]
fn an_apostrophe_is_text_and_a_backslash_escapes_a_brace() {
    let dir = scratch("apos2");
    // MessageFormat 2 has no apostrophe quoting; `\{` is a literal brace.
    write(
        &dir.join("locales/en.json"),
        "{ \"a\": \"b''c\", \"d\": \"x \\\\{ y\" }",
    );
    write(
        &dir.join("app.vyrn"),
        "import { i18n } from \"std/i18n\"\n\
         import { tA, tD } from i18n(\"./locales\")\n\
         fn main() -> Int64 { print(tA()) print(tD()) return 0 }\nimport { print } from \"std/io\"\n",
    );
    let out = vyrn()
        .arg("run")
        .arg(dir.join("app.vyrn"))
        .output()
        .expect("run");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let sout = String::from_utf8_lossy(&out.stdout);
    assert!(sout.contains("b''c"), "an apostrophe is text:\n{sout}");
    assert!(sout.contains("x { y"), "\\{{ -> literal brace:\n{sout}");
}

#[test]
fn an_unmatched_brace_fails_generation() {
    let dir = scratch("brace");
    write(
        &dir.join("locales/en.json"),
        "{ \"msg\": \"50% off { sale\" }",
    );
    write(
        &dir.join("app.vyrn"),
        "import { i18n } from \"std/i18n\"\n\
         import { t } from i18n(\"./locales\")\n\
         fn main() -> Int64 { return 0 }\n",
    );
    let out = vyrn()
        .arg("run")
        .arg(dir.join("app.vyrn"))
        .output()
        .expect("run");
    assert!(
        !out.status.success(),
        "an unmatched brace must fail generation"
    );
    let err =
        String::from_utf8_lossy(&out.stderr).to_string() + &String::from_utf8_lossy(&out.stdout);
    assert!(
        err.contains("key `msg` is not a message std/i18n reads"),
        "brace diagnostic naming the key:\n{err}"
    );
}

#[test]
fn a_dotted_vs_nested_key_collision_is_named() {
    let dir = scratch("dupkey");
    // "a.b" and {"a":{"b":...}} flatten to the same entry.
    write(
        &dir.join("locales/en.json"),
        "{ \"a.b\": \"x\", \"a\": { \"b\": \"y\" } }",
    );
    write(
        &dir.join("app.vyrn"),
        "import { i18n } from \"std/i18n\"\n\
         import { t } from i18n(\"./locales\")\n\
         fn main() -> Int64 { return 0 }\n",
    );
    let out = vyrn()
        .arg("run")
        .arg(dir.join("app.vyrn"))
        .output()
        .expect("run");
    assert!(
        !out.status.success(),
        "a duplicate flattened key must fail generation"
    );
    let err =
        String::from_utf8_lossy(&out.stderr).to_string() + &String::from_utf8_lossy(&out.stdout);
    assert!(
        err.contains("key `a.b` is defined twice"),
        "dup-key diagnostic:\n{err}"
    );
    assert!(
        !err.contains("` defined twice"),
        "must not surface as the confusing duplicate-fn error:\n{err}"
    );
}

#[test]
fn a_fn_name_key_collision_is_named() {
    let dir = scratch("clashkey");
    // home.title and homeTitle both make tHomeTitle.
    write(
        &dir.join("locales/en.json"),
        "{ \"home.title\": \"A\", \"homeTitle\": \"B\" }",
    );
    write(
        &dir.join("app.vyrn"),
        "import { i18n } from \"std/i18n\"\n\
         import { t } from i18n(\"./locales\")\n\
         fn main() -> Int64 { return 0 }\n",
    );
    let out = vyrn()
        .arg("run")
        .arg(dir.join("app.vyrn"))
        .output()
        .expect("run");
    assert!(
        !out.status.success(),
        "a fn-name key collision must fail generation"
    );
    let err =
        String::from_utf8_lossy(&out.stderr).to_string() + &String::from_utf8_lossy(&out.stdout);
    assert!(
        err.contains("keys `home.title` and `homeTitle` both name the function `tHomeTitle`"),
        "collision diagnostic listing both keys:\n{err}"
    );
    assert!(
        !err.contains("` defined twice"),
        "must not surface as the confusing duplicate-fn error:\n{err}"
    );
}

#[test]
fn demo_tests_run_green() {
    let demo = repo_file("examples/i18ndemo.vyrn");
    let out = vyrn().arg("test").arg(&demo).output().expect("vyrn test");
    let combined =
        String::from_utf8_lossy(&out.stdout).to_string() + &String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "demo tests failed:\n{combined}");
    assert!(
        combined.contains("4 passed, 0 failed"),
        "expected 4 green tests:\n{combined}"
    );
}

/// A `catalogue` writes no `Locale`, so it links beside a program's own `i18n`, and its
/// function reads no module state.
#[test]
fn a_catalogue_links_beside_a_program_s_own_i18n() {
    let dir = scratch("catalogue");
    write(&dir.join("locales/en.json"), "{ \"hi\": \"hello\" }");
    std::fs::create_dir_all(dir.join("errors")).unwrap();
    write(
        &dir.join("errors/en.json"),
        "{ \"bad\": \"bad {$locale}\" }",
    );
    write(
        &dir.join("app.vyrn"),
        "import { i18n, catalogue } from \"std/i18n\"\n\
         import * as t from i18n(\"./locales\")\n\
         import * as say from catalogue(\"./errors\")\n\
         fn main() -> Int64 { print(t.tHi()) print(say.tBad__En(\"row\")) return 0 }\nimport { print } from \"std/io\"\n",
    );
    let out = vyrn()
        .arg("run")
        .arg(dir.join("app.vyrn"))
        .output()
        .expect("run");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&out.stdout), "hello\nbad row\n");
}

/// Runs `main` beside `locales` and returns what it prints, or the refusal.
fn printed(tag: &str, locales: &[(&str, &str)], main: &str) -> Result<String, String> {
    let dir = scratch(tag);
    for (name, body) in locales {
        write(&dir.join(format!("locales/{name}.json")), body);
    }
    write(
        &dir.join("app.vyrn"),
        &format!(
            "import {{ i18n }} from \"std/i18n\"\nimport * as t from i18n(\"./locales\")\n\
             import {{ print }} from \"std/io\"\n{main}"
        ),
    );
    let out = vyrn()
        .arg("run")
        .arg(dir.join("app.vyrn"))
        .output()
        .unwrap();
    let text = |b: &[u8]| String::from_utf8_lossy(b).replace(['\u{a0}', '\u{202f}'], " ");
    if out.status.success() {
        Ok(text(&out.stdout))
    } else {
        Err(text(&out.stderr) + &text(&out.stdout))
    }
}

/// A tag is the program's: any type with `FromString` is content. Each language places
/// the tags where it wants them, and the lambda needs no written type.
#[test]
fn a_tag_is_what_the_program_makes_of_it() {
    let out = printed(
        "tags",
        &[
            (
                "en",
                r#"{ "ok": "I accept {#a}the {#b}terms{/b}{/a}{#br/}, {$who}." }"#,
            ),
            ("uk", r#"{ "ok": "{$who}: {#br/}{#a}{#b}умови{/b}{/a}." }"#),
        ],
        r#"
type Ink = { shown: String }
impl FromString for Ink { fn fromString(s: consume String) -> Ink { return Ink { shown: s } } }
fn all(inks: Array<Ink>) -> String { return String.join(inks.map(i -> i.shown.copy()), "") }
fn ink(mark: String, inks: Array<Ink>) -> Ink { return Ink { shown: mark + all(inks) + mark } }
fn show() {
    let line: Array<Ink> = t.ok(xs -> ink("_", xs), xs -> ink("*", xs), () -> Ink { shown: "/" }, "Ada")
    print(all(line))
    print(t.okText("Ada"))
}
fn main() -> Int64 { show() t.setLocale(t.Uk) show() return 0 }
"#,
    );
    assert_eq!(
        out.unwrap(),
        "I accept _the *terms*_/, Ada.\nI accept the terms, Ada.\nAda: /_*умови*_.\nAda: умови.\n"
    );
}

/// Two readers at once each get their own language, and the program's stays.
#[test]
fn a_message_that_takes_its_language_shares_it_with_no_task() {
    let out = printed(
        "tasks",
        &[
            ("en", r#"{ "hi": "Hello, {$name}!" }"#),
            ("uk", r#"{ "hi": "Вітаю, {$name}!" }"#),
        ],
        r#"
import { sleep, both } from "std/task"
import { Duration } from "std/time/duration"
fn answer(who: String, lang: t.Locale) -> String {
    let before = t.hi(who, locale: lang)
    await sleep(Duration.millis(10))
    return "\{before} \{t.hi(who, locale: lang)} \{t.hi(who)}"
}
fn main() -> Int64 {
    let r = await both(fork answer("Ada", t.En), fork answer("Olha", t.Uk))
    print(r.first)
    print(r.second)
    return 0
}
"#,
    );
    assert_eq!(
        out.unwrap(),
        "Hello, Ada! Hello, Ada! Hello, Ada!\nВітаю, Olha! Вітаю, Olha! Hello, Olha!\n"
    );
}

/// The language is the last argument of each function of a message, whatever else it
/// takes and in whichever order a language reads it, and a call without it is as before.
#[test]
fn every_function_of_a_message_takes_its_language() {
    let out = printed(
        "last",
        &[
            (
                "en",
                r#"{ "title": "Cart", "gift": "{$from} to {$to}", "tagged": "{#b}{$n :number}{/b} by {$who}{#br/}",
                    "items": ".input {$count :number} .match $count one {{{$count} item of {$of :integer}}} * {{{$count} items of {$of :integer}}}" }"#,
            ),
            (
                "uk",
                r#"{ "title": "Кошик", "gift": "для {$to} від {$from}", "tagged": "{$who}:{#br/} {#b}{$n :number}{/b}",
                    "items": ".input {$count :number} .match $count one {{{$of :integer}: {$count} товар}} few {{{$of :integer}: {$count} товари}} * {{{$of :integer}: {$count} товарів}}" }"#,
            ),
        ],
        r#"
type Ink = { shown: String }
impl FromString for Ink { fn fromString(s: consume String) -> Ink { return Ink { shown: s } } }
fn all(inks: Array<Ink>) -> String { return String.join(inks.map(i -> i.shown.copy()), "") }
fn bold(inks: Array<Ink>) -> Ink { return Ink { shown: "*" + all(inks) + "*" } }
fn show(lang: t.Locale) {
    print(t.title(locale: lang))
    print(t.tTitle(lang))
    print(t.t("title", locale: lang))
    print(t.gift("Ada", "Olha", locale: lang))
    print(t.gift(to: "Olha", locale: lang, from: "Ada"))
    print(t.items(3, 1234.0, locale: lang))
    print(t.tItems(count: UInt8(1), locale: lang, of: 9))
    print(all(t.tagged(bold, 1234, "Ada", () -> Ink { shown: "/" }, locale: lang)))
    print(t.taggedText(1234, "Ada", locale: lang))
}
fn main() -> Int64 {
    show(t.En)
    show(t.Uk)
    print(t.title() + t.t("title") + t.gift("a", "b"))
    t.setLocale(t.Uk)
    print(t.title() + t.t("title") + t.gift("a", "b") + t.title(locale: t.En))
    return 0
}
"#,
    );
    assert_eq!(
        out.unwrap(),
        "Cart\nCart\nCart\nAda to Olha\nAda to Olha\n3 items of 1,234\n1 item of 9\n*1,234* by Ada/\n1,234 by Ada\n\
         Кошик\nКошик\nКошик\nдля Olha від Ada\nдля Olha від Ada\n1 234: 3 товари\n9: 1 товар\nAda:/ *1 234*\nAda: 1 234\n\
         CartCarta to b\nКошикКошикдля b від aCart\n"
    );
}

/// `locale` is the argument that says the language, so a message has no other of that
/// name. A `catalogue` has no such argument.
#[test]
fn a_message_with_an_argument_or_a_tag_named_locale_is_refused() {
    for (tag, message, said) in [
        ("localearg", "in {$locale}", "`{$locale :string}`"),
        (
            "localetag",
            "in {#locale}it{/locale}",
            "`{#locale}..{/locale}`",
        ),
    ] {
        let err = printed(
            tag,
            &[("en", &format!(r#"{{ "a": {{ "b": "{message}" }} }}"#))],
            "fn main() -> Int64 { return 0 }\n",
        )
        .unwrap_err();
        assert!(
            err.contains(&format!("en.json:1:15: key `a.b` has {said}, and `locale` is the argument that says the language of a message: give it another name")),
            "{err}"
        );
    }
}

/// `t` answers with a text, so it takes no key whose message needs a value.
#[test]
fn a_key_whose_message_takes_a_value_is_no_key_of_t() {
    let locales = [("en", r#"{ "hi": "Hello, {$name}!", "ok": "{#b}Yes{/b}" }"#)];
    let out = printed(
        "tkey",
        &locales,
        "fn main() -> Int64 { print(t.t(\"ok\")) print(\"\\{t.transKey(\"hi\") == None}\") return 0 }\n",
    );
    assert_eq!(out.unwrap(), "Yes\ntrue\n");
    let err = printed(
        "tkeyarg",
        &locales,
        "fn main() -> Int64 { print(t.t(\"hi\")) return 0 }\n",
    )
    .unwrap_err();
    assert!(err.contains("\"hi\" is not a value of `TransKey`"), "{err}");
}

/// What a translation file names is refused at its message, and never in the written code.
#[test]
fn a_name_the_module_cannot_have_is_refused_at_its_message() {
    for (tag, json, said) in [
        (
            "dash",
            r#""my-key": "a""#,
            "3:11: key `my-key` makes no name of a function",
        ),
        (
            "dashpart",
            r#""a": { "b c": "a" }"#,
            "3:15: key `a.b c` makes no name of a function",
        ),
        (
            "word",
            r#""a": "{$type}""#,
            "3:6: key `a` has `{$type :string}`, and `type` is a word of Vyrn",
        ),
        (
            "wordtag",
            r#""a": "{#self/}""#,
            "3:6: key `a` has `{#self/}`, and `self` is a word of Vyrn",
        ),
        (
            "none",
            r#""a": "{$None}""#,
            "3:6: key `a` has `{$None :string}`, and `None` is a word of Vyrn",
        ),
        (
            "own",
            r#""a": "{$tA}""#,
            "3:6: key `a` has `{$tA :string}`, and `tA` is a function of the key",
        ),
        (
            "text",
            r#""a": "x", "a__En": "y""#,
            "3:20: key `a__En` takes the name of the text of key `a` in the locale `en`",
        ),
        (
            "types",
            r#""a": ".input {$bC :string} .match $bC x {{}} * {{}}", "a.b": ".input {$c :string} .match $c x {{}} * {{}}""#,
            "3:62: `{$c}` of key `a.b` has the type `TABC`, and so has `a`",
        ),
        (
            "kind",
            r#""a": [1]"#,
            "3:6: locale `en` is not a usable locale file \u{2014} `a` is no message",
        ),
        (
            "json",
            r#""a": "b" "c""#,
            "3:10: locale `en` is not a usable locale file",
        ),
    ] {
        let json = format!("{{\n  \"ok\": \"Ok\",\n{json} }}");
        let err = printed(tag, &[("en", &json)], "fn main() -> Int64 { return 0 }\n").unwrap_err();
        assert!(err.contains(&format!("en.json:{said}")), "{err}");
        assert!(!err.contains("expected identifier"), "{err}");
    }
}

/// A key that is a word of the language, or a number, keeps its function with the `t`.
#[test]
fn a_key_that_is_a_word_or_a_number_has_its_function() {
    let out = printed(
        "wordkey",
        &[("en", r#"{ "continue": "Go on", "type": "Type {$n :integer}", "404": "Lost", "__note": "x" }"#)],
        "fn main() -> Int64 { print(t.tContinue()) print(t.tType(3)) print(t.t404()) print(t.t(\"404\")) return 0 }\n",
    );
    assert_eq!(out.unwrap(), "Go on\nType 3\nLost\nLost\n");
}

#[test]
fn a_locale_file_that_names_no_type_of_its_own_is_refused() {
    for (tag, files, said) in [
        (
            "filetype",
            vec!["en", "locale"],
            "locale.json:1:1: `locale.json` makes the type `Locale`",
        ),
        (
            "filestring",
            vec!["string"],
            "string.json:1:1: `string.json` makes the type `String`",
        ),
        (
            "filenumber",
            vec!["12"],
            "12.json:1:1: `12.json` makes no name of a type",
        ),
        (
            "filetwice",
            vec!["pt-BR", "pt_BR"],
            "pt_BR.json:1:1: `pt-BR.json` and `pt_BR.json` both make the type `PtBR`",
        ),
    ] {
        let locales: Vec<_> = files.iter().map(|f| (*f, r#"{ "a": "x" }"#)).collect();
        let err = printed(tag, &locales, "fn main() -> Int64 { return 0 }\n").unwrap_err();
        assert!(err.contains(said), "{err}");
    }
}

#[test]
fn a_tag_one_language_leaves_out_is_named() {
    let err = printed(
        "tagdrift",
        &[
            ("en", r#"{ "ok": "I accept {#a}the terms{/a}." }"#),
            ("uk", r#"{ "ok": "Я приймаю умови." }"#),
        ],
        "fn main() -> Int64 { return 0 }\n",
    )
    .unwrap_err();
    assert!(
        err.contains("key `ok` takes no arguments here and `{#a}..{/a}` in `en`"),
        "{err}"
    );
}

/// A price, a date and a percentage are written as each language writes them, and a
/// program's own type is a number with one impl.
#[test]
fn a_value_is_written_as_its_language_writes_it() {
    let message =
        r#"{ "m": "{$sum :currency} {$off :percent} {$day :date length=long} {$n :number}" }"#;
    let out = printed(
        "formats",
        &[("en", message), ("uk", message), ("de-CH", message)],
        r#"
import { Money } from "std/money"
import { Decimal } from "std/decimal"
import { Figures } from "std/i18n/message-values"
import { civilOfDay } from "std/time"
type Cents = { value: Int64 }
impl Figures for Cents { fn figures(self) -> String { return (Float64(self.value) / 100.0).toString() } }
fn show(l: t.Locale) {
    t.setLocale(l)
    print(t.m(Money { amount: Decimal.of(1234), currency: "EUR" }, 0.15, civilOfDay(20000), Cents { value: 123456 }))
}
fn main() -> Int64 { show(t.En) show(t.Uk) show(t.DeCH) return 0 }
"#,
    );
    assert_eq!(
        out.unwrap(),
        "€1,234.00 15% October 4, 2024 1,234.56\n\
         1 234,00 EUR 15% 4 жовтня 2024 р. 1 234,56\n\
         EUR 1'234.00 15% 4. Oktober 2024 1'234.56\n"
    );
}

/// A NaN and an infinity are no number of a plural rule, as in `Intl.PluralRules`.
#[test]
fn what_is_no_number_has_the_plural_other() {
    let out = printed(
        "nan",
        &[(
            "ar",
            r#"{ "n": ".input {$n :number} .match $n one {{one}} two {{two}} few {{few}} many {{many}} * {{other}}" }"#,
        )],
        r#"fn main() -> Int64 {
    print("\{t.n(0.0 / 0.0)} \{t.n(1.0 / 0.0)} \{t.n(-1.0 / 0.0)} \{t.n(11)} \{t.n(3)}")
    return 0
}
"#,
    );
    assert_eq!(out.unwrap(), "other other other many few\n");
}

/// The key `0` holds for a zero with a sign, which a calculation gives.
#[test]
fn a_zero_with_a_sign_is_the_key_0() {
    let out = printed(
        "zero",
        &[(
            "en",
            r#"{ "n": ".input {$n :number} .match $n 0 {{none}} * {{some}}", "i": ".input {$n :integer} .match $n 0 {{none}} * {{some}}" }"#,
        )],
        "fn main() -> Int64 { print(\"\\{t.n(-0.0)} \\{t.i(-0.4)} \\{t.n(-0.4)}\") return 0 }\n",
    );
    assert_eq!(out.unwrap(), "none none some\n");
}

/// The word before the last item follows the sound of it in Spanish and its script in
/// Hebrew, as in `Intl.ListFormat`.
#[test]
fn the_last_item_of_a_list_chooses_the_word_before_it() {
    let list = r#"{ "m": "{$xs :list}" }"#;
    let out = printed(
        "lists",
        &[("en", list), ("es-MX", list), ("he", list)],
        r#"fn main() -> Int64 {
    for last in ["Irene", "historia", "hielo", "Ana", "דן"] {
        print("\{t.m(["A", "B", last.copy()], locale: t.EsMX)} \{t.m(["A", last.copy()], locale: t.He)}")
    }
    print("[\{t.m([], locale: t.EsMX)}] \{t.m(["A"], locale: t.He)} \{t.m(["A", "I"])}")
    return 0
}
"#,
    );
    assert_eq!(
        out.unwrap(),
        "A, B e Irene A ו-Irene\nA, B e historia A ו-historia\nA, B y hielo A ו-hielo\n\
         A, B y Ana A ו-Ana\nA, B y דן A ודן\n[] A A and I\n"
    );
}

/// A variant of a category its language does not have is dead text, and a warning says so.
#[test]
fn a_variant_that_no_number_reaches_is_a_warning() {
    let dir = scratch("dead");
    let plural = |select: &str| {
        format!(
            "{{\n  \"n\": \".input {{$n :number{select}}} .match $n one {{{{a}}}} few {{{{b}}}} * {{{{c}}}}\"\n}}"
        )
    };
    write(&dir.join("locales/en.json"), &plural(""));
    write(&dir.join("locales/uk.json"), &plural(""));
    write(&dir.join("locales/vi.json"), &plural(" select=exact"));
    write(
        &dir.join("app.vyrn"),
        "import { i18n } from \"std/i18n\"\nimport * as t from i18n(\"./locales\")\nfn main() -> Int64 { return t.n(2).byteLength }\n",
    );
    let out = vyrn()
        .arg("check")
        .arg(dir.join("app.vyrn"))
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{err}");
    for says in [
        "en.json:2:8: warning: the variant `few` of key `n` never shows: a number of `en` is `one`, `other`",
        "vi.json:2:8: warning: the variant `one` of key `n` never shows: under `select=exact` only an integer and `*` are keys",
        "vi.json:2:8: warning: the variant `few` of key `n` never shows",
    ] {
        assert!(err.contains(says), "{err}");
    }
    assert!(!err.contains("uk.json"), "{err}");
}

/// A program over `./signup` and its locales, where `edit` changes the two files first.
fn signed_up(tag: &str, edit: fn(String) -> String) -> Result<String, String> {
    let dir = scratch(tag);
    let signup = "export type Age = Int64 where adult: value >= 18\n\
                  export type SignUp = {\n    name: String where filled: value.byteLength > 0 where value.byteLength < 9,\n\
                  age: Age,\n    seats: Int64 where available: 1 <= value <= 8,\n    from: Int64,\n    until: Int64,\n\
                  } where inOrder: from < until\n";
    let rules = |adult: &str, filled: &str, seats: &str, order: &str, invalid: &str| {
        format!(
            r#"{{ "rules": {{ "Age": {{ "adult": "{adult}" }}, "SignUp": {{ "name": {{ "filled": "{filled}" }},
                "seats": {{ "available": "{seats}" }}, "inOrder": "{order}" }}, "json": {{ "type": "{filled}" }}, "invalid": "{invalid}" }} }}"#
        )
    };
    let en = rules(
        ".input {$min :number} .match $min one {{{$min} year}} * {{{$min} years}}",
        "Enter it",
        "{$min} to {$max :number}",
        "The start {#b}must{/b} be first",
        "Not valid",
    );
    let uk = rules(
        ".input {$min :number} .match $min one {{{$min} рік}} few {{{$min} роки}} many {{{$min} років}} * {{{$min} року}}",
        "Вкажіть",
        "{$min} до {$max :number}",
        "Початок {#b}має{/b} бути першим",
        "Неправильно",
    );
    write(&dir.join("signup.vyrn"), signup);
    write(&dir.join("locales/en.json"), &edit(en));
    write(&dir.join("locales/uk.json"), &edit(uk));
    write(
        &dir.join("main.vyrn"),
        r#"import { print } from "std/io"
import { i18n, ruleMessages } from "std/i18n"
import { setLocale, En, Uk } from i18n("./locales")
import { issueAt, issueText } from ruleMessages("./locales", "./signup")
import { SignUp } from "./signup"
fn show(json: String) {
    match fromJson<SignUp>(json) {
        Valid(s) => print("valid"),
        Invalid(issues) => {
            for i in issues { print("\{i.path}: \{issueText(i)}") }
            print("[\{issueAt(issues, "age")}] [\{issueAt(issues, "from")}]")
            print("\{issueText(issues[0], locale: En)} [\{issueAt(issues, "age", locale: En)}]")
        }
    }
}
fn main() -> Int64 {
    let json = "{\"name\":\"\",\"age\":2,\"seats\":9,\"from\":3,\"until\":1}"
    show(json)
    setLocale(Uk)
    show(json)
    show("{\"name\":\"longer than nine\",\"age\":\"x\",\"seats\":1,\"from\":1}")
    return 0
}
"#,
    );
    let out = vyrn()
        .current_dir(&dir)
        .args(["run", "main.vyrn"])
        .output()
        .unwrap();
    let text = |b: &[u8]| String::from_utf8_lossy(b).replace("\r\n", "\n");
    match out.status.success() {
        true => Ok(text(&out.stdout)),
        false => Err(text(&out.stderr)),
    }
}

/// A failed rule is said in the language of the reader with its own numbers, and a rule
/// without a name by `rules.invalid`. An issue that words itself keeps its words, unless
/// the locale has a message for it.
#[test]
fn a_failed_rule_is_said_in_the_reader_s_language() {
    assert_eq!(
        signed_up("rules", |s| s).unwrap(),
        "name: Enter it\nage: 18 years\nseats: 1 to 8\n: The start must be first\n[18 years] []\nEnter it [18 years]\n\
         name: Вкажіть\nage: 18 років\nseats: 1 до 8\n: Початок має бути першим\n[18 років] []\nEnter it [18 years]\n\
         name: Неправильно\nage: Вкажіть\nuntil: missing required field `until`\n[Вкажіть] []\nNot valid [Enter it]\n"
    );
}

/// The message of a rule without a name may have tags, as that of a named one may.
#[test]
fn the_message_of_a_rule_without_a_name_may_have_tags() {
    let out = signed_up("ruletags", |s| {
        s.replace("Not valid", "Not {#b}valid{/b}")
            .replace("Неправильно", "{#b}Неправильно{/b}")
    });
    assert!(out.unwrap().ends_with("\nNot valid [Enter it]\n"));
}

#[test]
fn a_message_of_a_rule_is_checked_against_the_rule() {
    let refused = |tag, edit, says: &str| {
        let err = signed_up(tag, edit).unwrap_err();
        assert!(err.contains(says), "{err}");
    };
    refused(
        "rulegone",
        |s| s.replace("\"Age\"", "\"Aged\""),
        "locales/en.json:1:1: `Age.adult` has no message: add `rules.Age.adult`\n",
    );
    refused(
        "rulevalue",
        |s| s.replace("$max", "$most"),
        "locales/uk.json:2:41: `{$most}` is no value of `SignUp.seats.available`, which has `min`, `max`\n",
    );
    refused(
        "rulekind",
        |s| s.replace("$max :number", "$max :date"),
        "`{$max}` is a number of `SignUp.seats.available`, so a message writes it alone or with `:number`\n",
    );
    refused(
        "ruleold",
        |s| s.replace("\"inOrder\"", "\"ordered\": \"x\", \"inOrder\""),
        "`rules.SignUp.ordered` is the message of no rule: no `where` has the name `SignUp.ordered`\n",
    );
    refused(
        "ruleinvalid",
        |s| s.replace("\"invalid\"", "\"wrong\""),
        "no message for a rule without a name: add `rules.invalid`\n",
    );
}
