//! The wasm target reclaims what it allocates.
//!
//! Parity cannot see memory, so these tests read `memory.buffer.byteLength` from
//! a Node host that keeps one instance alive across many calls, as `web/` does.
//! They assert a relation, not a number: memory after N calls equals memory
//! after 4N. That bounds the steady state and survives allocator changes.
//!
//! The host is the real `web/wasi-min.js`, copied to a `.mjs`, because the JS
//! half matters: the caller owns a `String` argument and hands it back through `__vyrn_free`.
//!
//! [`ROWS`] holds one export per census scenario and what it does to the heap;
//! every row is steady except the `keptForever` canary. The fixture strings are
//! ~900 bytes, so one leaked buffer is visible against the module's initial
//! 128 KiB. A closure scenario needs a stored closure: a lambda handed straight
//! to a `fn` parameter is monomorphized and allocates nothing.
//!
//! The later tests read the memory rows the editor's hover shows and run programs under the free
//! audit (`VYRN_LEAK_CHECK=1`). The Node tests skip without node, loudly under
//! `VYRN_REQUIRE_TOOLS`.

use crate::common;

use std::path::{Path, PathBuf};
use std::process::Command;

fn repo(rel: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(rel)
}

/// An export taking a `String` the JS caller allocated in the module, plus a
/// `String` the module allocates and drops. The argument is borrowed, so it
/// tests the host's release; `echo` tests the module's block-exit release.
const FIXTURE: &str = r#"let mut seen: Int64 = 0

export extern fn absorb(arg: String) {
    let echo = arg + "!"
    seen = seen + Int64(echo.byteLength)
}

fn main() -> Int64 {
    return 0
}
"#;

const DRIVER: &str = r#"import { readFile } from "node:fs/promises";
import { runVyrn } from "./wasi-min.mjs";

const bytes = await readFile(new URL("./mem.wasm", import.meta.url));
const arg = "x".repeat(900);

// A fresh instance per run, so the two answers are two steady states rather than
// one run's tail.
async function after(n) {
  const { exports, memory } = await runVyrn(bytes, {});
  for (let i = 0; i < n; i++) exports.absorb(arg);
  return memory.buffer.byteLength;
}

const n = Number(process.argv[2]);
console.log(await after(n));
console.log(await after(4 * n));
"#;

#[test]
fn the_wasm_heap_reaches_a_steady_state() {
    let Some(node) = common::node() else {
        eprintln!("NOTE: no node — wasm reclamation is unverified on this machine");
        return;
    };
    let dir = std::env::temp_dir().join(format!("vyrn-m6-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("mem.vyrn"), FIXTURE).unwrap();
    std::fs::write(dir.join("drive.mjs"), DRIVER).unwrap();
    std::fs::copy(repo("web/wasi-min.js"), dir.join("wasi-min.mjs")).unwrap();

    let build = Command::new(env!("CARGO_BIN_EXE_vyrn"))
        .arg("build")
        .arg(dir.join("mem.vyrn"))
        .args(["--target", "wasm", "-o"])
        .arg(dir.join("mem.wasm"))
        .output()
        .expect("vyrn build");
    assert!(
        build.status.success(),
        "build failed:\n{}",
        String::from_utf8_lossy(&build.stderr)
    );

    // At 20000 calls, a leaked 900-byte argument grows the heap by hundreds of
    // pages.
    let n = 5000;
    let out = Command::new(&node)
        .arg(dir.join("drive.mjs"))
        .arg(n.to_string())
        .output()
        .expect("node");
    assert!(
        out.status.success(),
        "node failed:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8_lossy(&out.stdout);
    let sizes: Vec<u64> = text
        .split_whitespace()
        .map(|s| s.parse().expect("a byte count"))
        .collect();
    assert_eq!(sizes.len(), 2, "expected two byte counts, got {text:?}");

    assert_eq!(
        sizes[0],
        sizes[1],
        "the wasm heap grew with the call count: {} bytes after {n} calls, {} after {}. \
         Four times the work must cost the same memory — a difference means something \
         allocated is never handed back.",
        sizes[0],
        sizes[1],
        4 * n
    );
    let _ = std::fs::remove_dir_all(&dir);
}

// The memory rows the editor's hover shows, as `symbols::analyze_judged` returns them.

/// `source`'s memory rows, one per binding: `line`, name, and the placer's words.
fn memory_rows(source: &str) -> String {
    let engine = vyrn_genwasm::engine();
    let a =
        vyrn_frontend::symbols::analyze_judged(source, None, Some(&*engine), &vyrn_lower::JUDGE);
    let mut out = String::new();
    for m in &a.memory {
        out.push_str(&format!("line {:<5} {:<16} {}\n", m.line, m.name, m.text));
    }
    out
}

/// A leaking scenario, plus one binding for every reason the printer names.
const WHY_FIXTURE: &str = r#"type Sizer = fn(Int64) -> Int64

// A type that DECLARES what it owns, holding no heap of its own. It is the
// fixture's alias case:
// a value rule 1 does not move, so a second name for one is an alias and neither
// name may release it. `Ref<T>` was the built-in case and is gone; a declared
// container is the live one: a heap value inside a container.
type Ticket = { id: Int64 }

impl Owned for Ticket {
    fn release(consume self) {
        print("released")
    }
}

fn mint(n: Int64) -> Ticket {
    return Ticket { id: n }
}

fn takes(s: String) -> Int64 {
    let named = s
    return named.byteLength
}

fn make(a: String, b: String) -> String {
    let whole = a + b
    return whole
}

fn borrow(s: String) -> String {
    return s.copy()
}

fn score(n: Int64) -> Int64 {
    return n * 2
}

fn main() -> Int64 {
    let a = "a"
    let b = "b"
    let c = true
    let kept = a + b
    let mut grown = a + b
    let branch = if c { a + b } else { a + "c" }
    let owner = a + b
    let alias = owner
    let given = a + b
    let n = takes(given)
    let gone = a + b
    drop gone
    let ticket = mint(1)
    let second = ticket
    let held = a + b
    let joined = a + b
    let picked = if c { joined } else { a + b }
    let sent = a + b
    let doubled = takes(sent)
    let flow = fromArray([1, 2])
    close(flow)
    let f: Sizer = x -> x + held.byteLength
    region {
        let arena = a + b
        print(arena)
    }
    print(kept)
    print(grown)
    print(branch)
    print(alias)
    print(picked)
    print(given)
    return n + second.id + f(1) + doubled
}
import { fromArray } from "std/stream"
import { print } from "std/io"
"#;

#[test]
fn a_memory_row_names_the_reason_a_binding_is_not_reclaimed() {
    let text = memory_rows(WHY_FIXTURE);
    let has = |needle: &str| {
        assert!(text.contains(needle), "expected {needle:?} in:\n{text}");
    };
    // Rules 1 to 3 reclaim `grown` (mut), `branch` (an if-expression) and
    // `given` (a read argument).
    has("kept             reclaimed at block exit — freeing the array buffer");
    has("grown            reclaimed at block exit — freeing the array buffer");
    has("branch           reclaimed at block exit — freeing the array buffer");
    has("given            reclaimed at block exit — freeing the array buffer");
    has("alias            reclaimed at block exit — freeing the array buffer");
    // A `region` is not a reason: `free` refuses an arena block by the class
    // word in its header, so the walk asks for a binding inside one like any other.
    has("arena            reclaimed at block exit — freeing the array buffer");
    // A binding that owns no heap has nothing to reclaim, so no row says so.
    assert!(!text.contains("NOT reclaimed — the type"), "{text}");
    // A lambda's capture is a deep snapshot, so the captured binding reclaims.
    has("held             reclaimed at block exit — freeing the array buffer");
    has("sent             reclaimed at block exit — freeing the array buffer");
    has("named            NOT reclaimed — it is a borrow of somebody else's value");
    // `let second = ticket` takes the value, so the report names both halves of
    // one move.
    has("ticket           moved at line 52 into the binding `second`");
    has("second           reclaimed at block exit — calling `Owned$Ticket$release`");
    // A join arm that yields the binding moves it; the other edge releases
    // it at the join.
    has("joined           moved at line 55 into a store");
    // Not leaks, and the report must not call them leaks.
    has("a                static data");
    has("gone             reclaimed by `drop` at line");
    has("whole            moved at line");
    has("owner            moved at line");
}

#[test]
fn a_linear_value_is_discharged_and_not_called_a_leak() {
    let text = memory_rows(WHY_FIXTURE);
    // A stream has a release, its `Owned` one, so `close(flow)` takes it as a
    // call takes any released value.
    assert!(
        text.contains("flow             moved at line 59 into `close(..)`"),
        "{text}"
    );
    assert!(!text.contains("NOT reclaimed — nothing releases"), "{text}");
}

/// What a shape does to the heap over four times the calls.
#[derive(PartialEq, Eq, Debug)]
enum Shape {
    /// Four times the work costs the same memory.
    Steady,
    /// Memory grows with the call count.
    Leaks,
}

/// One census scenario: its export and what it does.
struct Row {
    export: &'static str,
    today: Shape,
    why: &'static str,
}

const ROWS: &[Row] = &[
    Row {
        export: "control",
        today: Shape::Steady,
        why: "a local concat is freed at block exit — the control for every row below",
    },
    Row {
        export: "copyLocal",
        today: Shape::Steady,
        why: "`x.copy()` transfers, so the copy is reclaimed at block exit — \
              the row proves the builtin is not a leak",
    },
    Row {
        export: "ifExpr",
        today: Shape::Steady,
        why: "reclamation follows the type, and an if-expression that yields a \
              String yields a String — the expression's FORM stopped deciding",
    },
    Row {
        export: "mutString",
        today: Shape::Steady,
        why: "`mut` does not hide who owns the value after a \
              reassignment. Rule 1 says: the binding does, and it owns whatever it holds \
              last. Releasing the OLD value on a store is `selfAppend`'s row, so this row \
              does not reassign",
    },
    Row {
        export: "temporaryCall",
        today: Shape::Steady,
        why: "the unnamed String receiver of `.byteLength` is freed right \
              after the header read — the read was its last observer. The field exists \
              only on String, which is the type proof; the producer must transfer \
              ownership (`owned_fns`, lenders filtered by `facts`), which is the \
              ownership proof. A heap field of a temp RECORD stays out: extraction lends",
    },
    Row {
        export: "escapingAccumulator",
        today: Shape::Steady,
        why: "ownedness is per STORE, not per binding. `fold_store_owned` \
              proves each reassignment's old value has no other holder — the final \
              consume takes only the last value, so every store before it releases. \
              The old `slot_owns` gate abandoned the whole binding for that one consume",
    },
    Row {
        export: "conditionalMove",
        today: Shape::Steady,
        why: "Rule N: the still-owning edge releases what the other branch \
              consumed. The union at the merge says consumed, so block exit stays out of \
              it — the release sits ON THE EDGE, which is the one point where the path \
              that kept the value is known. 215.3 MB native before; one buffer after",
    },
    Row {
        export: "conditionalMoveMatch",
        today: Shape::Steady,
        why: "Rule N at a match join: one arm consumes, another only reads, the release \
              sits on the untouched arm's edge (its source index). The guards fail toward \
              the leak — a binder shadow, a scrutinee mention, or an arm value that could \
              alias the binding all refuse; a Binary value never can, so it does not",
    },
    Row {
        export: "conditionalMoveIfExpr",
        today: Shape::Steady,
        why: "Rule N at an if-expression join, the third join shape. The release sits \
              under the untouched branch's value — stack-neutral in the wasm lowering, \
              before the branch to the phi in the textual one — with the match's value \
              guard: the branch value must not be able to alias what the edge frees",
    },
    Row {
        export: "revivedBinding",
        today: Shape::Steady,
        why: "The take is real, but the binding is provably re-established — the last \
              event is an owning write at the let's own loop set and branch path, every \
              take precedes it, and no early exit sits between — so block exit releases \
              the FINAL value. A conditional revive, or a return/break/`?` in the \
              window, refuses toward the leak",
    },
    Row {
        export: "consumedParamRead",
        today: Shape::Steady,
        why: "A `consume` parameter is a value the frame OWNS, and it was the one owned \
              value with no row — released only if the body wrote `drop v`. It is keyed \
              by its `Param` node now, exactly as a `let` is keyed by its statement; a \
              param that is moved on, dropped, or returned still releases nothing, and \
              a declared release runs at the callee's exit in all three engines",
    },
    Row {
        export: "temporaryArrayLength",
        today: Shape::Steady,
        why: "The container counterpart of `temporaryCall`: `.length` on an unnamed \
              Array the frame owns frees the receiver — buffer and elements — right \
              after the count is read. The producer's return KIND is the filter \
              (FreeSmallArr/FreeMap join FreeArr); a declared release never \
              enters the set, so the free is always silent",
    },
    Row {
        export: "temporaryRecordField",
        today: Shape::Steady,
        why: "A heap field of a temporary record: `names_a_place` called every field \
              read a borrow, but a field of a value NOBODY owns has no owner to borrow \
              from — the binding owns the extracted buffer now, and its block exit \
              releases it. The record aggregate itself is by value, so for a record \
              whose only heap is the extracted field, the transfer is complete",
    },
    Row {
        export: "temporaryRecordScalar",
        today: Shape::Steady,
        why: "A scalar field of a temporary record: the read is the record's last \
              observer, so the record is freed whole right after it — deep, so its \
              heap fields go too. A heap or `lazy` field, or an aggregate one (an \
              address INTO the record), stays out; a `Deep` producer is admitted \
              only while the program declares no `impl Owned` anywhere",
    },
    Row {
        export: "temporaryChainedField",
        today: Shape::Steady,
        why: "`makeTag(..).label.byteLength` — the receiver is a heap field of a record               temporary. The `@fieldof:` marker carries the producer through the lender               filter, and `own` admits it without the Deep gate: what the edge frees is               the FIELD it read, a String or container, silent either way",
    },
    Row {
        export: "prependLoop",
        today: Shape::Steady,
        why: "A `+` always allocates, so the store releases what it replaced. The guard was               \"does the new value mention the place\", which is right for `a = @push(a, i)`               and wrong for a concat; the append spine hid it, because the shape that reaches               the general store is a PREPEND and nobody writes one in a hot loop until they do",
    },
    Row {
        export: "selfAppend",
        today: Shape::Steady,
        why: "a store releases what the place held, and a module-state accumulator \
              grows in place. The reset hands back the last call's buffer and the eight \
              appends reallocate one",
    },
    Row {
        export: "fieldOverwrite",
        today: Shape::Steady,
        why: "`r.field = v` releases the old field after the new value is built",
    },
    Row {
        export: "optionString",
        today: Shape::Steady,
        why: "an `if let` whose scrutinee is a TEMPORARY gets the reclamation row \
              a `let` gets, keyed by the statement. The payload may escape the arm, so the \
              release depends on recording that. The binders bind to the statement's row, \
              so every `return`, \
              store, capture and handover this pass already writes lands on it, and a row with \
              nothing written is a value the arms did not hand on. The release runs on a drop \
              frame of its own, so an arm that returns early releases it too",
    },
    Row {
        export: "lambdaLoop",
        today: Shape::Steady,
        why: "a stored closure owns its capture block, so the block is freed at \
              block exit and the loop stops allocating one per turn. The copy rule 1 then \
              demands is DERIVED over the defunctionalized closure enum — one function per \
              module, a switch from tag to block size, then one malloc and one memcpy — \
              because a copy site cannot measure a size the tag decides at run time. \
              Copy and release are both SHALLOW: two lambdas over one \
              String build two blocks holding one pointer, so a deep release would free it \
              twice. A captured String therefore still leaks, and `Gone::Captured` already \
              says why nothing else releases it either",
    },
    Row {
        export: "elementLeak",
        today: Shape::Steady,
        why: "an `Array<T>` releases its ELEMENTS as well as its buffer. Built-in rows are \
              seeded; what it needs is the PROOF that the elements are the array's own, and \
              rule 2 supplies it: every route \
              into an element is a store, and a store of a borrow or of a projection is \
              refused. The compiler's own back doors were two: `m.keys()` and \
              `sa.toArray()` handed back a fresh \
              buffer holding somebody else's element WORDS. Both copy. An \
              element is released the way its own type is, so an `Array<Record>` releases \
              its records",
    },
    Row {
        export: "recordFields",
        today: Shape::Steady,
        why: "an aggregate releases its PLACES. A record hands its insides out as \
              projections, and rule 2 refuses all three spellings of that, so the row is \
              sayable, and a record built per call gives its two Strings back with \
              it",
    },
    Row {
        export: "takenField",
        today: Shape::Steady,
        why: "a take moves a field out of a record and leaves a hole, and the \
              release walk is the TYPE — which does not know the field left. The hole set \
              travels from `movecheck` to `own` to the emitter, so the record is \
              reclaimed MINUS the place it gave away. The row is the arithmetic: N turns \
              allocate two Strings and free two — N, not 2N and not 0. Where the walk cannot be \
              told, the binding still leaks whole: a declared `release` is a user function, a \
              path that is not a chain of record fields is not a place a static walk reaches, \
              and a write that fills the hole already released what the take gave away",
    },
    Row {
        export: "slotsContainer",
        today: Shape::Steady,
        why: "`std/collections/slots` declares `impl<T> Owned for Slots<T>`, and the release gives \
              back every element and then the five buffers. Two refusals had to move for it — \
              a `mut` binding may take a declared release (the interpreter reads the slot now), \
              and a generic impl carries a row (the drop site solves the type arguments and asks \
              for the instance). The third — `drop v` where `v: T` — moved back: the release \
              drops its ARRAYS now, never a bare `T`, and the Param pass was laundering the \
              record rule, so it is refused. A heap value inside a container is released for a \
              container that knows what it owns, and leaks for one that cannot",
    },
    Row {
        export: "keysLoop",
        today: Shape::Steady,
        why: "a `for` over a TEMPORARY owns the snapshot, so it releases it — \
              `optionString`'s row for an `if let` over a temporary, at the second statement \
              that can walk \
              one, with the same `names_a_place` guard. The loop VARIABLE is bound to that row, so \
              every way an element can leave the body writes on it: a store \
              (`fs.push(Field { key: k, .. })`, which `httpInput` does), a `return`, a `drop`, a \
              capture. A row that says the value left is reclaimed from not at all — the elements \
              the body kept stay allocated and the buffer with them, which is a leak and not a \
              double free. One rule had to be added for it: a map takes its KEY, because both \
              backends write the key pointer into `keys[len]` and copy nothing, so \
              `for k in base.keys() { hs[k] = .. }` (`httpHeaders`) is a move nothing recorded. \
              Measured native, 2000 turns over 100 65-byte keys: 6 MB peak before elements were \
              released, 24 MB after, 4 MB with this row — and 4 MB again at four times the turns",
    },
    Row {
        export: "mapRepeatKey",
        today: Shape::Steady,
        why: "A map takes its key, so the map releases the key it does not keep. `movecheck` \
              refuses a BORROWED key, since otherwise `m[ks[i]] = v` gives one buffer two \
              owners while the map LITERAL refuses the \
              same borrow — and what arrives at `map_set` is therefore always a value the map \
              may own. The hit path used to drop that value on the floor, so every repeat in a \
              histogram loop leaked a key, and the `.copy()` the new rule requires would have \
              paid for it once per turn. Measured native, 200 thousand inserts of one 3-byte \
              key: 10.29 MB peak before, 4.09 MB after",
    },
    Row {
        export: "mapReplaceValue",
        today: Shape::Steady,
        why: "the same rule as `mapRepeatKey`, for the other thing the map took. A store over \
              a key the map already holds put the new value in the slot and released nothing, \
              so `Map<String, String>` leaked the previous String on every repeat — the value \
              half was missed one line from where the key half was fixed. It reaches any \
              owning value type: a String, an `Array<T>`, a record with String fields. \
              Measured native, 200 thousand stores over one key with ~200-byte values: 12.99 \
              MB peak before, 3.26 MB after",
    },
    Row {
        export: "mapRemoveEntry",
        today: Shape::Steady,
        why: "`remove` gives up the WHOLE entry, so the key and the value both go back. \
              Neither did: the runtime's `map_remove_at` is handed two strides and no types, so \
              it cannot release either — at that ABI the value is `esz` anonymous bytes. The obligation belongs to the call site, where \
              the two types are known, and the entry is read out of its slots BEFORE the \
              removal, which may move the survivors over them. An insert-then-remove loop leaked one key \
              String plus the value's heap a turn, unbounded, which is every cache eviction. \
              Measured native, 200 thousand insert-and-remove turns with ~200-byte values: \
              19.48 MB peak before, 3.26 MB after",
    },
    Row {
        export: "mapChurn",
        today: Shape::Steady,
        why: "A removal leaves a hole in the map's columns. The one that makes the holes \
              outnumber the entries closes them, and so does an insert that finds no free \
              position. If neither did, a map of 20 entries would double for as long as keys \
              come and go",
    },
    Row {
        export: "argsBlock",
        today: Shape::Steady,
        why: "`args()` handed back an array whose data pointer was `ptrs + 4` — an address \
              four bytes past a block rather than a block. `free` reads the class word at \
              `p - HDR`, which there is the allocation's own header slack: always zero, \
              below `MIN_CLASS`, so the free was refused without a word and `drop xs` \
              reclaimed nothing. Native `__vyrn_args` hands back a fresh `malloc` and has \
              always been freeable, so this was one backend alone. Copying `argv[1..]` down \
              into slot 0 as the elements are built buys back an allocation base, and drops \
              two more per-call blocks with it: the copy of the program name that the `+ 4` \
              left stranded, and the host's staging blob, which native does not have at all \
              because `main` stashes the argv it was handed. Measured on this harness before \
              the fix, a hundred `args()` a call: 1,703,936 bytes after 500 calls and \
              6,488,064 after 2,000; 131,072 at both after it",
    },
    Row {
        export: "clockRead",
        today: Shape::Steady,
        why: "`monotonic()` asks the runtime whether `VYRN_FIXED_TIME` is set, and that \
              reaches `envGet`, which asks WASI for the whole environment. The answer \
              points into the blob WASI writes, so the blob cannot be freed — and it was \
              allocated per call, so a program that polls the clock or reseeds in a loop \
              grew the heap by a blob a turn until `malloc` trapped. Reading the \
              environment once and holding the pair in the two dead class heads makes the \
              comment that always claimed it (\"the two callers run once per process\") \
              true. Measured on this harness before the fix, a hundred \
              `monotonic()` a call: 9,109,504 bytes after 500 calls and 11,534,336 \
              after 2,000; 8,323,072 at both after it",
    },
    Row {
        export: "bytesRejected",
        today: Shape::Steady,
        why: "`stringFromBytes` allocates the String's buffer before it scans, and a \
              refusal of invalid UTF-8 left with the message and without the buffer. Rejecting input in a loop is what a parser does with \
              anything it did not write, so this leaked one block a turn for as long as the \
              buffer has been allocated up front. One free at the join covers both exits; \
              the block is not the arena's on any path, because a region records only the \
              `str_temporary` shapes and this call's type is a `Result`. Measured here \
              before the fix over 900 rejected bytes a call: 589,824 bytes after 500 calls \
              and 2,162,688 after 2,000; 131,072 at both after it. The row is on the direct \
              backend only — the textual one frees the buffer on both exits already",
    },
    Row {
        export: "returnedString",
        today: Shape::Steady,
        why: "rule 3 makes a return the caller's, and across this boundary the               caller is `wasi-min.js` — it decodes the String, then hands the block back               through `__vyrn_free`. An export that would lend one does not compile",
    },
    Row {
        export: "selfReferring",
        today: Shape::Steady,
        why: "a type that reaches ITSELF is released part by part, as any type is. \
              `type Twig = Fork` over `type Fork = { name: String, kids: Array<Twig> }` has no bottom to a walk the \
              emitter expands in place, so the emitter writes one release function per type, \
              and the walk of `Array<Twig>` calls `Twig`'s again. The row is four ~900-byte \
              Strings a call in a tree, under a record that only reaches one. The depth is \
              the language's own: a release of a chain 10,000 deep is 10,000 native frames, \
              measured to overflow the default 1 MiB Windows stack at 11,000, where an \
              ordinary recursive Vyrn walk over the same chain overflows at 20,000",
    },
    Row {
        export: "injectedJson",
        today: Shape::Steady,
        why: "the type is in an INJECTED module. `std/json` is linked by \
              the `toJson` desugar rather than by an import, and the linker renames its every \
              declaration by prefix. `Json` refers to itself, so its release and its copy are \
              each a walk that calls itself: a copy \
              shares nothing, so the tree and its copy are released once each. It builds one \
              object of two ~900-byte Strings a turn, copies it, and emits both — a leak \
              grows it, and a double free traps rather than reading steady, which is why \
              `examples/copy.vyrn` runs the same shape on three engines",
    },
    Row {
        export: "exprTemporary",
        today: Shape::Steady,
        why: "a String an EXPRESSION allocated has no binding, so `own` — which \
              keys every release on a `let` — had nothing to write a row against. `\"n\" + \
              i.toString()` leaked the `@str` result at every turn of a loop, and so did \
              every hole of an interpolation, because `\"a\\{x}b\\{y}\"` folds left into \
              nested `@concat`s and only the outermost result ever reaches a name. The \
              consumer is the only place that knows the temporary exists and knows it is \
              finished with, so the release goes there: `@concat`, a String `+`, `@str` \
              and the in-place append each free an operand the expression itself \
              allocated. Safe because all four COPY out of their operands, and because \
              `@str` and `@concat` cannot be shadowed — the lexer produces no leading \
              `@`, which is the argument `ban_append_expr` already stands on. It stood \
              aside inside a `region` until the region triage; the arena refuses its own \
              blocks at `free`, so the operand is handed back at every depth. En route it \
              settled a DIVERGENCE: `@str` of a \
              String was the identity on the direct backend and a strdup on the textual \
              one, so a lone hole — `let t = \"\\{s}\"`, no literal piece and therefore \
              no `@concat` above it — released one buffer twice on wasm and copied on \
              native. Both copy now, which is what lets one rule answer for both. \
              Measured native before the fix, `\"n\" + i.toString()` in a loop: 19.9 MB \
              peak at 250,000 turns and 54.1 MB at four times that; 4.06 MB at both \
              after it. Removing any one of the four frees makes this row grow",
    },
    Row {
        export: "localAccumulator",
        today: Shape::Steady,
        why: "`own`'s static-data rule read the INITIALIZER. `let mut \
              acc = \"\"` starts at a data-segment literal, so the whole binding answered \
              `Fate::Static` and the heap buffer the last `acc = acc + …` left was never \
              freed — the opening line of every accumulator in this language. The rule asks \
              whether the binding can CHANGE now, and a `mut` one is released by its slot's \
              final value like any other. A slot that still holds the literal — a loop that \
              never runs, a branch that assigns another literal — frees nothing, because \
              `@__vyrn_str_free` reads a `cap` of 0 as static and returns. Measured on the \
              direct backend before the fix, over a smaller shape: 851,968 bytes after \
              500 calls and 3,211,264 after 2,000; this row's own ~900-byte turns read \
              8,323,072 against 32,899,072. It waited on the row below this one — \
              releasing a reassigned accumulator is what made a `String` returned out of a \
              `region` reachable, and that shape corrupted the native heap until the arena \
              stopped handing out a pointer 8 bytes inside its block",
    },
    Row {
        export: "callArgument",
        today: Shape::Steady,
        why: "the call argument: a value the ARGUMENT EXPRESSION built has no binding either, \
              so `own` had nothing to write a row against and `width(tagged(seen))` leaked \
              every turn where `let s = tagged(seen)` on the line above did not. The name was \
              the whole difference — the proof was never missing, only the place to write it \
              down. `movecheck` records the argument's node address and the callee's verdict; \
              a `read` parameter that keeps nothing is released by the caller after the call, \
              and rules 2 and 3 are what make `read` mean that. The row runs BOTH halves, \
              because either alone is a bug: `wrap(tagged(seen))` hands its temporary to a \
              position `note_retention` recorded, nothing is freed at the call, and the `Twig` \
              gives it back once at block exit — free it here too and the row does not grow, \
              it double frees. Measured native over `width(label(i))` in a loop before the \
              rule: 14.62 MB at 250,000 turns and 49.12 MB at four times that, which is 48.2 \
              bytes a turn — the String header and its buffer. After it: 3.94 MB and 4.26 MB. \
              Make the retention question answer `Unknown` everywhere and this row leaks \
              again, which is the negative test. The row carries the class NEXT DOOR too: \
              `\"n\" + tagged(seen)` feeds a call result to the OPERATOR lowering rather \
              than to a call, so it was in neither the call-argument class nor the expression \
              operand class — that one frees an operand that allocated its own value, and a call \
              result is one whose CALLEE decides. A String `+` is `@concat` written as an \
              operator, so its operands take the same verdict and the same guards. Measured \
              native over `\"n\" + label(i)` in a loop before the rule: 15.74 MB at 250,000 \
              turns and 50.25 MB at four times that; 3.95 MB and 3.57 MB after it",
    },
    Row {
        export: "regionArena",
        today: Shape::Steady,
        why: "the arena. Every dynamic String bound inside a `region` is the arena's to \
              reclaim, and this backend had no arena. `region_exit` bumped a counter and reclaimed nothing, on \
              the recorded argument that `malloc` here never freed either, which stopped \
              being true once wasm reclaimed. So the one construct built for bounded memory \
              was the one \
              construct that made this target unbounded: an audit measured 13.4 MB native \
              against 3,664.5 MB and `out of memory` under wasmtime, for 20,000 turns of a \
              concatenation loop inside a region — and after the arena, 27.7 MB and a clean \
              exit. `arena_route` routes what a lexically-inside-a-region allocation asks \
              for, `rt.region_free` hands the frame's blocks back at the closing brace, \
              and `rt.region_pop` leaves them alone on the one edge that carries one out. \
              Lexical routing, like the textual backend's: routing on the RUNTIME depth would \
              put a callee's String in a caller's arena, where the escape guard never looked. \
              The release side asks nothing about the depth — `free` refuses an arena block \
              by the class word in its header — so \
              this row measures the arena and nothing else. Take `arena_route` out and this \
              row leaks",
    },
    Row {
        export: "regionCopy",
        today: Shape::Steady,
        why: "the arena's SET. The row above proves the arena reclaims; this one proves the two \
              backends put the same blocks in it. The textual backend routes at the ALLOCATION \
              — every `Gen::str_alloc` made while a region is open draws from the arena — and \
              this one routed at the EXPRESSION, keeping the value of a node `own::str_temporary` \
              said yes to. A `copy` is not one of those nodes and its buffer is not the node's \
              value, it is one level down, so `let t = s.copy()` inside a region was the arena's \
              natively and nobody's here: the walk stood off inside a region and nothing \
              recorded it. 400,000 turns read 17.5 MB against native's 3.6 MB. The routing is \
              at the allocation on both backends now (`Fn_::arena_route`, at the sites \
              `Gen::str_alloc` is called from), and the walk asks for every block it holds — \
              so a block under a container has one owner, and it is the one the block header \
              names",
    },
    Row {
        export: "regionRebind",
        today: Shape::Steady,
        why: "the other half of the row above, and it was the one place this rule was \
              deliberately inexact. A store inside a region took no snapshot at all, on the \
              argument that a `String` the place holds is the arena's and the snapshot would \
              free it a second time — so a container reassigned inside a region handed its \
              old buffer to nobody, on both backends alike. The argument was wrong about who \
              owns the block: `free` refuses an arena block by its class word, so a snapshot \
              may ask for every buffer and the arena keeps the ones that are its. So the \
              store carries no region gate, and `Fn_::store_bufs` filters nothing",
    },
    Row {
        export: "consumingLoop",
        today: Shape::Steady,
        why: "`for x in consume xs` takes the buffer, and the row the PLACE has \
              says `Moved` — which is the truth about the place and was the end of the matter, \
              so nothing freed the buffer at all. The loop is its last owner and releases it at \
              every exit, the way a loop over a temporary releases its snapshot. `check_take` \
              has already refused a borrowed root and refused module state, so the value is this \
              frame's; the take is what stops the `let` from releasing it too. An early `break` \
              is safe for the reason the whole row is: the loop variable binds to this row, so a \
              body that hands ONE element on marks the row gone and the container leaks whole — \
              a row that survives to the exit is a body that kept nothing, and the release then \
              gives back the visited and the unvisited elements alike, each exactly once",
    },
    Row {
        export: "matchTemporary",
        today: Shape::Steady,
        why: "a `match` whose scrutinee is a TEMPORARY owns what it holds, so the match \
              releases it — `optionString`'s `if let` row at the third construct that walks one. \
              An `if let` and a `for` each got a statement row and a `match` got none, \
              because a match is an EXPRESSION and there was no statement to key on; the row \
              is keyed by the match expression's own node address instead, and `movecheck` \
              writes on it whenever an arm hands the payload out. A row nothing wrote on is a \
              scrutinee the arms did not keep, and releasing it is what closes the row. \
              `match makeResult(i) { Ok(s) => s.byteLength, .. }` leaked one `Option`'s heap \
              per turn on both compiling backends and the identical `if let` did not — \
              measured native at 3,000,000 turns, 141.7 MB before and 3.6 MB after. The row \
              was not written at all inside a `region` until the region triage; the match \
              releases its temporary at every depth now, and `free` refuses the block if the \
              arena minted it",
    },
    Row {
        export: "keptForever",
        today: Shape::Leaks,
        why: "the canary. Every row above says `Steady`, and so does a measurement that \
              stopped measuring — a driver calling nothing, exports that vanished from the \
              module, a `byteLength` read that no longer moves. This export keeps every \
              buffer it makes in module state, on purpose, so the `Leaks` arm of the \
              comparison is exercised by something. If this row ever reads `Steady`, the \
              table is not looking at the heap and none of the verdicts above mean anything. \
              It is not a defect and no phase will fix it: an array that is never emptied is \
              supposed to hold what it was given",
    },
];

/// One export per row. The strings are ~900 bytes so one leaked buffer is
/// visible against the 128 KiB the module starts with.
fn shapes_fixture() -> String {
    let pad = "x".repeat(900);
    format!(
        r#"import {{ Slots }} from "std/collections/slots"
import {{ Json, JsonField, emit, JStr, JArr, JObj }} from "std/json"
import {{ args }} from "std/env"
import {{ monotonic }} from "std/time"
import {{ stringFromBytes }} from "std/text"

let mut seen: Int64 = 0

let mut acc: String = ""

type Bump = fn(Int64) -> Int64

type Row = {{ name: String, n: Int64 }}

type Doc = {{ title: String, body: String }}

/// A type that reaches ITSELF — `Twig` holds `Array<Twig>`, the shape
/// `std/vyx.syntax`'s `VyxNode` and `std/web/graphql`'s `GqlSel` have.
type Tip = {{ value: String }}
type Fork = {{ name: String, kids: Array<Twig> }}
type Twig = Tip | Fork

/// A record that merely REACHES the self-referring type.
type Bough = {{ root: Twig, label: String }}

let mut row: Row = Row {{ name: "", n: 0 }}

let mut keyed: Map<String, Int64> = [:]

/// Bytes that are not UTF-8, filled on the first call: a module-state
/// initializer may call nothing, and the point of holding them here is that a
/// `stringFromBytes` turn allocates only what the call itself allocates.
let mut bad: Array<UInt8> = []

/// A ~900-byte literal. It lives in the data segment, so calling this allocates
/// nothing — every allocation below is the concatenation, and only that.
fn tag() -> String {{
    return "{pad}"
}}

/// The recommended fallible style, whose temporary scrutinee needs a
/// reclamation row of its own.
fn maybe(x: String) -> Option<String> {{
    return Some(x + "!")
}}

export extern fn control() {{
    let s = tag() + "!"
    seen = seen + Int64(s.byteLength)
}}

/// The copy is a fresh buffer with one owner, released at block
/// exit exactly as `control`'s concatenation is.
export extern fn copyLocal() {{
    let s = tag() + "!"
    let c = s.copy()
    seen = seen + Int64(c.byteLength)
}}

export extern fn ifExpr() {{
    let c = seen % 2 == 0
    let s = if c {{ tag() + "a" }} else {{ tag() + "b" }}
    seen = seen + Int64(s.byteLength)
}}

/// A `mut` String. The keyword does not disqualify a binding from
/// reclamation: the binding owns its buffer and the block frees it.
///
/// It does not reassign. A store that overwrites an owning place must release
/// what was there — see `selfAppend` below, which is the
/// same hole through module state.
export extern fn mutString() {{
    let mut s = tag() + "!"
    seen = seen + Int64(s.byteLength)
}}

/// A PREPEND in a loop, which no in-place append can serve: the old buffer is
/// not a prefix of the new one, so `s = "x" + s` must allocate and the store
/// must release what it replaced.
///
/// THE LEAK THIS PINS. The store's release was skipped whenever the new value
/// mentioned the place at all — right for `a = @push(a, i)`, which grows the old
/// buffer and hands it back, and wrong for a `+`, because `__vyrn_str_concat`
/// always calls `__vyrn_str_new` and memcpy's both operands. It stayed invisible
/// because `s = s + x` is caught by the append spine and never reaches the
/// general store. Measured before the fix: 9.9 GB over 50,000 calls of a
/// 200-iteration loop, where the append form used 4.2 MB.
export extern fn prependLoop() {{
    let mut s = ""
    let mut i = 0
    while i < 200 {{
        s = "abcdefghij" + s
        i = i + 1
    }}
    seen = seen + Int64(s.byteLength)
}}

/// The shape a server has: module state reset and then grown.
/// `examples/bin` and `examples/shelf` both rebuild module state per request.
///
/// Both halves of the store rule are here. The reset releases the buffer the last call
/// built, and the self-append grows the new one IN PLACE rather than building a
/// fresh buffer per turn and abandoning the old — which is what a module-state
/// accumulator would do if every append joined into a text of its own.
///
/// It resets, and it has to. An accumulator that only ever grows has no bounded
/// steady state to assert: its memory IS the string it built. What that costs is
/// `examples/membench.vyrn`'s question, and it answers it.
export extern fn selfAppend() {{
    acc = ""
    let mut i = 0
    while i < 8 {{
        acc = acc + "0123456789"
        i = i + 1
    }}
    seen = seen + Int64(acc.byteLength)
}}

export extern fn fieldOverwrite() {{
    row.name = tag() + "x"
    seen = seen + Int64(row.n)
}}

export extern fn optionString() -> Int64 {{
    if let Some(s) = maybe(tag()) {{
        return Int64(s.byteLength)
    }}
    return 0
}}

export extern fn lambdaLoop() {{
    let mut i = 0
    while i < 32 {{
        let k = i
        let f: Bump = x -> x + k
        seen = seen + f(i)
        i = i + 1
    }}
}}

/// A heap value inside a container. Both the array's buffer and the
/// String in it are reclaimed at block exit.
///
/// A release that walks elements would free the same pointers twice
/// wherever a shallow view exists, such as a `m.keys()` that hands back a
/// FRESH buffer holding the map's OWN key pointers. There are no views: the
/// three builtins that could make one copy their elements, so the only
/// route into an element is a store, and rule 2 refuses storing a borrow.
export extern fn elementLeak() {{
    let mut xs: Array<String> = []
    xs.push(tag() + "!")
    seen = seen + Int64(xs.length)
}}

/// A heap value inside a container that DECLARES what it owns.
///
/// The same heap element as `elementLeak`, in a `Slots<String>` instead of a bare
/// `Array<String>`. The slab is `mut` — `insert` takes `modify self` — so this
/// row also proves the `mut` half: a `mut` binding takes a declared release,
/// and all five buffers go back.
/// The owning place releases what it holds, through a RECORD.
///
/// A record built per call, holding two ~900-byte Strings and never handed on.
/// Without a record row `release_kind(Record)` answers `None`, so both
/// buffers leak once per call while the identical `Option<Doc>` one line over
/// releases both — one type, two verdicts, an `Option` apart.
export extern fn recordFields() {{
    let d = Doc {{ title: tag() + "t", body: tag() + "b" }}
    seen = seen + Int64(d.title.byteLength) + Int64(d.body.byteLength)
}}

/// `consume d.title` moves the field out; the record's release
/// walk skips it and hands back `body` alone, so the loop allocates two Strings
/// a turn and frees two. Leaving `d` unreclaimed leaks `body` once per
/// turn; under a walk that did not skip, `title` would be freed twice
/// — which this harness cannot see and parity can.
export extern fn takenField() {{
    let mut i = 0
    while i < 4 {{
        let d = Doc {{ title: tag() + "t", body: tag() + "b" }}
        let t = consume d.title
        seen = seen + Int64(t.byteLength) + Int64(d.body.byteLength)
        i = i + 1
    }}
}}

export extern fn slotsContainer() {{
    let mut s: Slots<String> = Slots.new()
    let h = s.insert(tag() + "!")
    seen = seen + s.length
}}

/// The price of copying views. `m.keys()` copies its keys, and the snapshot
/// a `for` walks is a temporary — which owns what it holds, so the loop gives
/// back one buffer and one String per key. The map is built once and kept in
/// module state, so the only allocation per call is the snapshot.
export extern fn keysLoop() {{
    if keyed.length == 0 {{
        keyed[tag() + "a"] = 1
        keyed[tag() + "b"] = 2
    }}
    for k in keyed.keys() {{
        seen = seen + Int64(k.byteLength)
    }}
}}

/// The other half of "a map takes its key": the map releases the key it does not
/// keep. Every call hands the map a freshly built key it already holds, so the
/// hit path runs every time and the map keeps nothing new. Before the release
/// the surplus key was dropped on the floor — one ~900-byte String a call, which
/// is what a histogram loop over repeated words leaks.
export extern fn mapRepeatKey() {{
    let mut m: Map<String, Int64> = [:]
    m[tag() + "r"] = 1
    m[tag() + "r"] = 2
    m[tag() + "r"] = 3
    seen = seen + m.length
    drop m
}}

/// The value half of the same rule. The map holds one key throughout and the
/// value under it is replaced twice a call, so the two ~900-byte Strings the
/// stores displace are the only allocation this can leak — and it did, because
/// the hit path stored over the old value and released nothing.
export extern fn mapReplaceValue() {{
    let mut m: Map<String, String> = [:]
    m["k" + "ey"] = tag() + "1"
    m["k" + "ey"] = tag() + "2"
    m["k" + "ey"] = tag() + "3"
    seen = seen + m.length
    drop m
}}

/// Both halves at once, through the other way a map gives an entry up. Every
/// call inserts a built key with a ~900-byte value and removes it again, so the
/// map is empty at the `drop` and the entry it dropped is the whole allocation.
export extern fn mapRemoveEntry() {{
    let mut m: Map<String, String> = [:]
    m["k" + "ey"] = tag() + "v"
    if m.remove("key") {{
        seen = seen + 1
    }}
    seen = seen + m.length
    drop m
}}

/// A map that outlives the call and takes a new key for each one it gives up, so
/// it holds 20 entries after 100 removals a call.
let mut churned: Map<String, String> = [:]
let mut turns = 0

export extern fn mapChurn() {{
    for i in 0..100 {{
        churned["key \{{turns}}"] = "value \{{turns}}"
        churned.remove("key \{{turns - 20}}")
        turns = turns + 1
    }}
    seen = seen + churned.length
}}

/// `args()` gives back a block a `drop` can reach. The array is empty here — a
/// page has no argv — so a hundred turns a call is a hundred pointer blocks and a
/// hundred staging blobs, and nothing else: exactly the two allocations the call
/// makes for itself.
export extern fn argsBlock() {{
    let mut i = 0
    while i < 100 {{
        let xs = args()
        seen = seen + xs.length
        i = i + 1
    }}
}}

/// The injected clock. Every `monotonic()` asks the runtime whether
/// `VYRN_FIXED_TIME` is set, which reads the whole environment; the answer
/// points into the blob WASI writes, so the blob is held rather than freed.
/// Held ONCE: a hundred turns a call allocate on the first turn of the first
/// call and nothing after it.
export extern fn clockRead() {{
    let mut i = 0
    while i < 100 {{
        seen = seen + monotonic().toNanos()
        i = i + 1
    }}
}}

/// A REJECTED `stringFromBytes` gives its buffer back. The bytes are module state
/// and the `Err` payload is an interned message, so the buffer the call allocates
/// for the copy is the only thing a turn can leak.
export extern fn bytesRejected() {{
    if bad.length == 0 {{
        let mut i = 0
        while i < 900 {{
            bad.push(255)
            i = i + 1
        }}
    }}
    let r = match stringFromBytes(bad) {{
        Ok(s) => s.byteLength,
        Err(e) => e.byteLength,
    }}
    seen = seen + r
}}

/// The row `keysLoop` is one keyword away from. The loop TAKES
/// the array, so the binding's row says it moved and nothing else will ever free
/// it. Two ~900-byte elements and one buffer per call, and the loop hands all
/// three back at its exit.
export extern fn consumingLoop() {{
    let mut xs: Array<String> = []
    xs.push(tag() + "a")
    xs.push(tag() + "b")
    for x in consume xs {{
        seen = seen + Int64(x.byteLength)
    }}
}}

/// A region. Three ~900-byte Strings a call, all of them the arena's: the
/// closing brace is what reclaims them, and the release walk that asks for them
/// too is refused by the class word in their headers. The brace reclaimed
/// nothing on this backend until `arena_route` and `rt.region_free` — and the
/// numbers that measured the difference are on the `regionArena` row above.
export extern fn regionArena() {{
    region {{
        let a = tag() + "a"
        let b = tag() + a
        let c = b + "!"
        seen = seen + Int64(c.byteLength)
    }}
}}

/// The same arena, asked about the block a `copy` makes rather than the one a
/// `+` makes. A routing rule that misses the copy leaks it: the block is the
/// frame's then, and the frame's walk is where it comes back. The rule did miss
/// it — the expression-level rule read the NODE, and a copy allocates one level
/// under its node.
export extern fn regionCopy() {{
    region {{
        let s = tag() + "!"
        let t = s.copy()
        seen = seen + Int64(t.byteLength)
    }}
}}

/// The price of the same routing, paid in the other direction. The store
/// snapshot inside a region was refused outright, because a `String` block was
/// read as the arena's and the snapshot would free it twice. The refusal was
/// blunt: an `Array` buffer is NEVER the arena's (`Gen::array_n_to_heap`), so
/// reassigning a container inside a region handed its old buffer to nobody. The
/// snapshot asks for every buffer now and `free` refuses the arena's, which is
/// what this row measures.
export extern fn regionRebind() {{
    region {{
        let mut xs: Array<Int64> = []
        let mut i = 0
        while i < 100 {{
            xs.push(i)
            i = i + 1
        }}
        xs = []
        seen = seen + xs.length
    }}
}}

/// Four ~900-byte Strings a call, in a tree that refers to itself,
/// under a record that only reaches one.
export extern fn selfReferring() {{
    let mut kids: Array<Twig> = []
    kids.push(Tip(tag() + "a"))
    kids.push(Tip(tag() + "b"))
    let b = Bough {{ root: Fork(tag() + "r", kids), label: tag() + "l" }}
    seen = seen + Int64(b.label.byteLength)
}}

/// The release of a type declared in an INJECTED module, under the reserved
/// spelling the linker renames it to.
///
/// `toJson` below is what injects `std/json`, and the import beside it is a HAND
/// import of the same module — both link modes in one program, which is the
/// arrangement that had to have one type key rather than two. It also runs the
/// composition: `Json` declares `Copy` too, so `doc` and `mirror` are two trees
/// and each is released exactly once.
/// What INJECTS `std/json`. The loader links the module because this function
/// MENTIONS `toJson`; nothing calls it, so the row below measures the tree and
/// not the encoder.
fn jsonAnchor() -> String {{
    return toJson(Doc {{ title: "", body: "" }})
}}

/// A String an EXPRESSION allocated, which no binding names.
///
/// `tag()` hands back a data-segment literal and allocates nothing, so every
/// byte here is a concatenation: the two halves of `joined`, the hole that
/// renders `joined + "y"`, the copy `@str` makes of it, and the inner join of
/// the interpolation spine. Only the outermost result of each statement reaches
/// a name. The last shape is the in-place append, whose operand the fast path
/// copies in and must then release.
///
/// Removing the free in `@concat`, in the `+` lowering, or in the append makes
/// this row grow.
export extern fn exprTemporary() {{
    let joined = (tag() + "a") + (tag() + "b")
    let held = "x\{{joined + "y"}}z"
    acc = ""
    acc = acc + (tag() + "u")
    seen = seen + Int64(held.byteLength) + Int64(acc.byteLength)
}}

/// A LOCAL String accumulator, which is the shape every
/// generator in `std/` is written in.
///
/// The buffer is the one the loop grew, not the literal the binding opened with,
/// and the release runs on the slot's FINAL value. Ten turns of ~900 bytes so
/// one missed release is a page rather than a rounding error. Reverting the
/// `mut` clause in `own::fate` makes this row read 8,323,072 bytes at 500 calls
/// against 32,899,072 at 2,000 — four times the calls, four times the memory,
/// which is the leak stated as the relation this file asserts.
export extern fn localAccumulator() {{
    let mut out = ""
    let mut i = 0
    while i < 10 {{
        out = out + tag()
        i = i + 1
    }}
    seen = seen + Int64(out.byteLength)
}}

export extern fn injectedJson() {{
    let mut fs: Array<JsonField> = []
    fs.push(JsonField {{ key: tag() + "k", value: JStr(tag() + "v") }})
    // Sixteen short nodes beside the two ~900-byte ones. A `Json` payload is
    // WIDE, so it travels in a heap block no Vyrn surface names, and a release
    // that skips the boxes leaks one block per node. Two nodes would be 32
    // bytes a call and hide inside a page; thirty-six are a kilobyte a call
    // and do not.
    let mut xs: Array<Json> = []
    let mut i = 0
    while i < 16 {{
        xs.push(JStr("node"))
        i = i + 1
    }}
    fs.push(JsonField {{ key: "kids", value: JArr(xs) }})
    let doc: Json = JObj(fs)
    let mirror = doc.copy()
    seen = seen + 1
}}

/// A temporary scrutinee at the third construct that walks one. Nothing leaves
/// the arms — both hand back a number — so this `match` is the scrutinee's last
/// owner and releases it, as the identical `optionString` one screen up
/// does: a `match` is an expression and had no
/// statement to key a row on.
export extern fn matchTemporary() {{
    let n = match maybe(tag()) {{
        Some(s) => s.byteLength,
        None => 0,
    }}
    seen = seen + Int64(n)
}}

export extern fn returnedString() -> String {{
    return tag() + "!"
}}

fn work(n: Int64) -> Int64 {{
    return n + 1
}}

/// A task result that OWNS heap, so a dropped task has something to release
/// besides the box it sits in — and something this harness can SEE, which 8
/// bytes of box per call was not.
fn tagged(n: Int64) -> String {{
    if n < 0 {{
        return "-"
    }}
    return tag() + "!"
}}

/// A `read` parameter that keeps nothing — rules 2 and 3 refuse every way it
/// could. It reads its argument and answers a number, which is what makes the
/// caller the temporary's only owner.
fn width(s: String) -> Int64 {{
    return Int64(s.byteLength)
}}

/// The call-argument row. The temporary
/// `tagged(seen)` builds has no binding, and `width` keeps nothing, so the
/// CALLER releases it after the call.
///
/// The other half of the rule — a position that KEEPS what it is given — is not
/// measurable here and has its own test (`the_retained_argument_is_not_freed_at_the_call`
/// in `tests/parity.rs`). A builder that puts a `read` argument into a value it
/// returns LENDS that value, so the caller may not release the value either: the
/// shape leaks whatever this rule does, a finding of its own and 78 sites
/// of this corpus. A leaking shape cannot be a steady row;
/// a double free is what that test is for, and a double free is not a leak.
export extern fn callArgument() {{
    seen = seen + width(tagged(seen))
    // The class next door, and the same 48 bytes: a call result fed to a `+`.
    // It reaches the OPERATOR lowering rather than a call, so it was in neither
    // the call-argument class nor the expression operand class, which frees an operand
    // that ALLOCATED its own value, and `tagged(seen)` is a call whose callee
    // decides. `s` names the concatenation, so a leak here is the operand's.
    let s = "n" + tagged(seen)
    seen = seen + Int64(s.byteLength)
}}

/// The CANARY, and the only row here that is meant to grow.
///
/// Every other row asserts `Steady`, which is the state a broken measurement
/// also reports: a driver that called nothing, a build whose exports vanished,
/// or a `byteLength` read that stopped moving would leave the whole table green
/// while checking nothing. So one export keeps every buffer it makes, on
/// purpose, and its row says `Leaks`. It fails if the detector stops detecting,
/// which is the half the other twenty rows structurally cannot cover.
///
/// It is not a defect and there is nothing to fix: a module-state array that is
/// never emptied is SUPPOSED to hold what it was given. That is what makes it a
/// safe canary — no later phase will ever flip this row.
let mut kept: Array<String> = []

export extern fn keptForever() {{
    kept.push(tag() + "!")
    seen = seen + Int64(kept.length)
}}

/// A TEMPORARY. `fresh()` returns a String the caller owns, it is
/// read for its length, and nothing binds it — so `drop_slots`, which is keyed
/// on `let`, has no row for it and nothing releases it.
///
/// The interpreter reclaims this one for free: `Val::Str` is an `Rc<String>`.
/// The compiled backends carry no refcount and rely on an analysis that is not
/// asked. Measured on the same program, 20,000 rounds: 8.5 MB interpreted
/// against 313.9 MB native.
export extern fn temporaryCall() {{
    seen = seen + Int64(fresh().byteLength)
}}

fn fresh() -> String {{
    return tag() + "!"
}}

/// An accumulator whose LAST value escapes. `Gen::slot_owns` asks
/// whether the binding is in `drop_slots` — the set released at block exit — and
/// one consumed into a record is not, so no assignment in its life releases what
/// it replaced. Every intermediate leaks; only the last one is given back, by
/// `b` at the end of the block.
///
/// The same loop with `acc` merely RETURNED is steady, which is what makes this
/// a defect rather than a cost: 4.2 MB against 9.9 GB over 50,000 calls.
type Held = {{ s: String }}

export extern fn escapingAccumulator() {{
    let mut acc = ""
    let mut i = 0
    while i < 8 {{
        acc = acc + tag()
        i = i + 1
    }}
    let b = Held {{ s: consume acc }}
    seen = seen + Int64(b.s.byteLength)
}}

/// Rule N: a CONDITIONAL move. One branch gives the value away, the
/// other only reads it, both continue to the join — so the move checker's
/// union says "consumed" and block exit releases nothing, on the path where
/// nothing consumed anything. 215.3 MB native over 200,000 rounds of a
/// 1,000-byte value, taking the non-moving branch every time.
fn takeIt(v: consume String) -> Int64 {{
    return v.byteLength
}}

export extern fn conditionalMove() {{
    let s = tag() + tag()
    if seen < 0 {{
        seen = seen + takeIt(consume s)
    }} else {{
        seen = seen + Int64(s.byteLength)
    }}
}}

/// Rule N at a MATCH join: the same asymmetry, one arm consuming and
/// one only reading, with the release on the untouched arm's edge — the arm's
/// source index instead of then/else.
export extern fn conditionalMoveMatch() {{
    let s = tag() + tag()
    seen = seen + match pick(seen) {{
        Ok(v) => takeIt(consume s) + v,
        Err(v) => Int64(s.byteLength) - v + v,
    }}
}}

fn pick(n: Int64) -> Result<Int64, Int64> {{
    if n < 0 {{ return Ok(n) }}
    return Err(n)
}}

/// A `consume` parameter the body only READS. The callee owns it and
/// releases it at exit; otherwise only an explicit `drop v` would, and a
/// body without one would leak its argument every call.
fn readOnly(v: consume String) -> Int64 {{
    return Int64(v.byteLength)
}}

export extern fn consumedParamRead() {{
    let s = tag() + tag()
    seen = seen + readOnly(consume s)
}}

/// The container case: `.length` on an unnamed Array the frame owns.
fn makeNums(n: Int64) -> Array<Int64> {{
    let mut a: Array<Int64> = []
    let mut i = 0
    while i < n {{
        a.push(i)
        i = i + 1
    }}
    return a
}}

export extern fn temporaryArrayLength() {{
    seen = seen + makeNums(64).length
}}

/// The last receiver case: a field of a TEMPORARY record. A heap
/// field is read out of a value NOBODY owns, so the binding takes ownership
/// (`names_a_place` does not call it a borrow); a scalar field is the
/// record's last observer, so the record is freed whole after the read.
type Tag = {{ label: String, n: Int64 }}

fn makeTag(i: Int64) -> Tag {{
    return Tag {{ label: tag(), n: i }}
}}

export extern fn temporaryRecordField() {{
    let x = makeTag(seen).label
    seen = seen + Int64(x.byteLength)
}}

export extern fn temporaryRecordScalar() {{
    seen = seen + makeTag(seen).n
}}

/// The CHAINED projection: the receiver of `.byteLength` is itself a heap
/// field of a record temporary, and freeing it frees only the field it read.
export extern fn temporaryChainedField() {{
    seen = seen + Int64(makeTag(seen).label.byteLength)
}}

/// Untake: the value is taken, the binding is provably re-established,
/// and block exit releases the FINAL value — the taken one is the callee's,
/// which `drop`s it (the language's contract for a read-only `consume`).
fn takeDrop(v: consume String) -> Int64 {{
    let n = Int64(v.byteLength)
    drop v
    return n
}}

export extern fn revivedBinding() {{
    let mut s = tag() + tag()
    seen = seen + takeDrop(consume s)
    s = tag() + tag()
    seen = seen + Int64(s.byteLength)
}}

/// Rule N at an `if`-EXPRESSION join — the third join shape, same
/// asymmetry, the release under the untouched branch's value.
export extern fn conditionalMoveIfExpr() {{
    let s = tag() + tag()
    seen = seen + (if seen < 0 {{ takeIt(consume s) }} else {{ Int64(s.byteLength) }})
}}

fn main() -> Int64 {{
    return 0
}}
"#
    )
}

/// Reads every row's two byte counts, a fresh instance per count so the two
/// answers are two steady states rather than one run's tail.
const SHAPES_DRIVER: &str = r#"import { readFile } from "node:fs/promises";
import { runVyrn } from "./wasi-min.mjs";

const bytes = await readFile(new URL("./shapes.wasm", import.meta.url));
const names = process.argv.slice(3);
const n = Number(process.argv[2]);

// `returnedString` is the export-return row. Nothing here names it: the
// module's own `vyrn:exports` section says the result is a String, so the
// wrapper decodes it and releases it. This row is
// therefore also the section's end-to-end test: without it the pointer comes
// back as a number and the buffer leaks.
async function after(name, calls) {
  const { exports, memory } = await runVyrn(bytes);
  for (let i = 0; i < calls; i++) exports[name]();
  return memory.buffer.byteLength;
}

for (const name of names) {
  console.log(name, await after(name, n), await after(name, 4 * n));
}
"#;

#[test]
fn the_census_shapes_hold_their_measured_baseline() {
    let Some(node) = common::node() else {
        eprintln!("NOTE: no node — the census baseline is unmeasured on this machine");
        return;
    };
    let dir = std::env::temp_dir().join(format!("vyrn-shapes-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("shapes.vyrn"), shapes_fixture()).unwrap();
    std::fs::write(dir.join("drive.mjs"), SHAPES_DRIVER).unwrap();
    std::fs::copy(repo("web/wasi-min.js"), dir.join("wasi-min.mjs")).unwrap();

    let build = Command::new(env!("CARGO_BIN_EXE_vyrn"))
        .arg("build")
        .arg(dir.join("shapes.vyrn"))
        .args(["--target", "wasm", "-o"])
        .arg(dir.join("shapes.wasm"))
        .output()
        .expect("vyrn build");
    assert!(
        build.status.success(),
        "build failed:\n{}",
        String::from_utf8_lossy(&build.stderr)
    );

    // 500 and 2000. `selfAppend` is quadratic in the call count, so
    // a larger N buys nothing and costs minutes.
    let n = 500;
    let mut cmd = Command::new(&node);
    cmd.arg(dir.join("drive.mjs")).arg(n.to_string());
    for r in ROWS {
        cmd.arg(r.export);
    }
    let out = cmd.output().expect("node");
    assert!(
        out.status.success(),
        "node failed:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8_lossy(&out.stdout);

    let mut lines = text.lines();
    for r in ROWS {
        let line = lines
            .next()
            .unwrap_or_else(|| panic!("no reading for `{}`", r.export));
        let cols: Vec<&str> = line.split_whitespace().collect();
        assert_eq!(cols.len(), 3, "expected `name n 4n`, got {line:?}");
        assert_eq!(cols[0], r.export, "the driver answered out of order");
        let (a, b): (u64, u64) = (cols[1].parse().unwrap(), cols[2].parse().unwrap());
        let seen = if b > a { Shape::Leaks } else { Shape::Steady };
        assert_eq!(
            seen,
            r.today,
            "`{}` moved: it reads {:?}, and this table says {:?}.\n  \
             {} bytes after {n} calls, {} after {}.\n  \
             baseline: {}\n  \
             If a later phase fixed it, flip this row to Shape::Steady. If nothing \
             meant to change it, something regressed.",
            r.export,
            seen,
            r.today,
            a,
            b,
            4 * n,
            r.why
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// `a ?? b` is a `match` the parser spells, so its result has no recorded type;
/// the declared reading answers it as it answers `?`.
#[test]
fn a_nullish_result_has_its_payload_type_in_the_memory_rows() {
    let text = memory_rows(
        r#"fn pick(o: Option<Int64>) -> Int64 {
    let v = o ?? 0
    return v
}

fn main() -> Int64 {
    let s: Option<String> = Some("x")
    let t = s.copy() ?? "y"
    print("{t}
")
    return pick(Some(3))
}
import { print } from "std/io"
"#,
    );
    assert!(
        !text.contains("unknown"),
        "a `??` result has a type:
{text}"
    );
    assert!(
        !text.contains("  v  "),
        "a heapless binding has no row:
{text}"
    );
    assert!(
        text.contains("t                reclaimed at block exit — freeing the array buffer"),
        "{text}"
    );
}

// A join arm that hands out a name bound outside an enclosing loop. The arm
// moves the outer name (`core::Builder::alias_out`) and the `let` owns the
// join's result (`core::Builder::owned_binding`), so the move would repeat
// once per turn (`examples/loopalias.vyrn`). The kernel refuses it. These tests pin the
// sentence at every join form, and the two shapes that are not it: the menu's
// `.copy()`, and a rebind, which binds nothing per turn.

/// `vyrn check` over one source, as its whole standard error.
fn check_text(stem: &str, source: &str) -> (bool, String) {
    let dir = std::env::temp_dir().join(format!("vyrn-loopalias-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join(format!("{stem}.vyrn"));
    std::fs::write(&file, common::with_imports(source)).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_vyrn"))
        .arg("check")
        .arg(&file)
        .output()
        .expect("vyrn check");
    let _ = std::fs::remove_file(&file);
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stderr).to_string(),
    )
}

const LOOP_ALIAS_IF: &str = r#"fn main() -> Int64 {
    let names: Array<String> = ["a", "b"]
    let mut n = 0
    let mut i = 0
    while i < 3 {
        let picked = if i > 0 { names } else { ["z"] }
        n = n + picked.length
        i = i + 1
    }
    print("\{n}")
    return 0
}
import { print } from "std/io"
"#;

const LOOP_ALIAS_MATCH: &str = r#"fn main() -> Int64 {
    let names: Array<String> = ["a", "b"]
    let opts: Array<Option<Int64>> = [None, Some(1), Some(2)]
    let mut n = 0
    let mut i = 0
    while i < 3 {
        let picked: Array<String> = match opts[i] { None => ["z"], Some(_) => names }
        n = n + picked.length
        i = i + 1
    }
    print("\{n}")
    return 0
}
import { print } from "std/io"
"#;

/// The `for` spelling of the same loop, so the refusal does not depend on which
/// statement wrote the back edge. The loop VARIABLE is minted inside the mark,
/// so each turn's element is its own and only the container is refused.
const LOOP_ALIAS_FOR: &str = r#"fn main() -> Int64 {
    let names: Array<String> = ["a", "b"]
    let mut n = 0
    for c in [1, 2, 3] {
        let picked = if c > 1 { names } else { ["z"] }
        n = n + picked.length
    }
    print("\{n}")
    return 0
}
import { print } from "std/io"
"#;

/// The second door: an argument position binds no name a reader wrote, and the
/// unnamed temporary owns and releases the join's result just the same. The
/// store into `n` is a rebind, and a rebind's flag answers for that expression
/// and no expression inside it.
const LOOP_ALIAS_ARGUMENT: &str = r#"fn size(xs: Array<String>) -> Int64 {
    return xs.length
}

fn main() -> Int64 {
    let names: Array<String> = ["a", "b"]
    let mut n = 0
    let mut i = 0
    while i < 3 {
        n = n + size(if i > 0 { names } else { ["z"] })
        i = i + 1
    }
    print("\{n}")
    return 0
}
import { print } from "std/io"
"#;

#[test]
fn a_join_arm_may_not_hand_an_outer_name_out_of_a_loop() {
    let sentence = "`names` may not be handed out of an arm inside a loop: the result is \
                    released on every turn, and `names` is bound outside the loop";
    for (stem, src) in [
        ("if", LOOP_ALIAS_IF),
        ("match", LOOP_ALIAS_MATCH),
        ("for", LOOP_ALIAS_FOR),
        ("argument", LOOP_ALIAS_ARGUMENT),
    ] {
        let (ok, err) = check_text(stem, src);
        assert!(!ok, "the {stem} form was accepted; it double-frees:\n{err}");
        assert!(err.contains(sentence), "the {stem} form said:\n{err}");
        assert!(
            err.contains("fix: `names.copy()` if the arm should hand out a value of its own"),
            "the {stem} form's menu:\n{err}"
        );
    }
}

#[test]
fn the_copy_the_menu_offers_is_accepted_and_a_rebind_is_untouched() {
    let (ok, err) = check_text(
        "copied",
        &LOOP_ALIAS_IF.replace("{ names }", "{ names.copy() }"),
    );
    assert!(ok, "the fix the menu names was refused:\n{err}");

    // A rebind releases once, at the name's own block exit, however many turns
    // wrote it. `std/html.vyrn`'s `attrKey` has this shape.
    let (ok, err) = check_text(
        "rebound",
        r#"fn main() -> Int64 {
    let mut names: Array<String> = ["a", "b"]
    let mut i = 0
    while i < 3 {
        names = if i > 0 { names } else { ["z"] }
        i = i + 1
    }
    print("\{names.length}")
    return 0
}
import { print } from "std/io"
"#,
    );
    assert!(ok, "a rebind is not a second owner:\n{err}");
}

// `place_frames` files a whole-value row under four keys: the exit, a join's
// edge, an arm's binder, and a store. The report counts all four. Each arm of a
// returned `match` is an exit of its own, so a name held at both has two rows.

const RETURNED_MATCH: &str = r#"type R = { id: Int64 }
type Pack = { j: String }

fn mk() -> Pack {
    return Pack { j: "x" + "y" }
}

fn go() -> Int64 {
    let arg = mk()
    return match fromJson<R>(arg.j) {
        Valid(v) => v.id,
        Invalid(i) => 0,
    }
}

fn main() -> Int64 {
    print("\{go()}")
    return 0
}
import { print } from "std/io"
"#;

#[test]
fn a_name_held_at_a_returned_match_is_reported_reclaimed_and_is() {
    let dir = std::env::temp_dir().join(format!("vyrn-retmatch-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("m.vyrn");
    std::fs::write(&file, common::with_imports(&RETURNED_MATCH)).unwrap();

    let text = memory_rows(RETURNED_MATCH);
    assert!(
        text.contains(
            "arg              reclaimed at block exit — releasing what the { j: String } holds"
        ),
        "the rows of both arms:\n{text}"
    );

    // The free audit on the same program confirms the report.
    let run = Command::new(env!("CARGO_BIN_EXE_vyrn"))
        .env("VYRN_LEAK_CHECK", "1")
        .arg("run")
        .arg(&file)
        .output()
        .expect("vyrn run");
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(
        run.status.code(),
        Some(0),
        "the free audit: {}",
        String::from_utf8_lossy(&run.stderr)
    );
}

// A function and a projection member of one name: a call `shout(..)` names
// the function, because a function always wins, so its result owns a String
// and is not a view into its argument.
const SHADOWED_PROJECTION: &str = r#"type Ledger = { labels: Array<String> }

impl Index for Ledger {
    fn at(read self, i: Int64) -> read String {
        return self.labels[i]
    }

    fn shout(read self, i: Int64) -> read String {
        return self.labels[i]
    }
}

fn shout(s: String) -> String {
    return s + "!"
}

fn main() -> Int64 {
    let r = shout("ab" + "cd")
    print(r)
    return 0
}
import { print } from "std/io"
"#;

#[test]
fn a_call_named_like_a_projection_member_owns_the_function_result() {
    let dir = std::env::temp_dir().join(format!("vyrn-shoutproj-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("s.vyrn");
    std::fs::write(&file, common::with_imports(&SHADOWED_PROJECTION)).unwrap();
    let vyrn = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_vyrn"))
            .env("VYRN_LEAK_CHECK", "1")
            .args(args)
            .arg(&file)
            .output()
            .expect("vyrn")
    };
    let run = vyrn(&["run"]);
    let _ = std::fs::remove_dir_all(&dir);
    let text = memory_rows(SHADOWED_PROJECTION);
    assert!(
        text.contains("r                reclaimed at block exit — freeing the array buffer"),
        "{text}"
    );
    let audit = String::from_utf8_lossy(&run.stderr);
    assert_eq!(run.status.code(), Some(0), "the free audit: {audit}");
}

// Two protocols declare `eat`, one reading its String and one consuming
// it. A call passes its temporary as the impl it dispatches to declares, in
// either impl order: a read where the callee consumes is a double free, a
// consume where it reads is a leak.
const SHARED_METHOD_NAME: &str = r#"type P = { x: Int64 }

type Q = { y: Int64 }

protocol Qa {
    fn eat(read self, s: String) -> Int64
}

protocol Pa {
    fn eat(read self, s: consume String) -> Int64
}

impl Qa for Q {
    fn eat(read self, s: String) -> Int64 {
        return s.byteLength + self.y
    }
}

impl Pa for P {
    fn eat(read self, s: consume String) -> Int64 {
        let t = s
        return t.byteLength + self.x
    }
}

fn mk(n: Int64) -> String {
    return "ab" + "\{n}"
}

fn main() -> Int64 {
    let p = P { x: 1 }
    let q = Q { y: 2 }
    print(p.eat(mk(1)))
    print(q.eat(mk(2)))
    return 0
}
import { print } from "std/io"
"#;

#[test]
fn a_method_call_passes_its_argument_as_the_dispatched_impl_declares() {
    let dir = std::env::temp_dir().join(format!("vyrn-sharedeat-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let (qa, pa) = (
        SHARED_METHOD_NAME.find("impl Qa").unwrap(),
        SHARED_METHOD_NAME.find("impl Pa").unwrap(),
    );
    let end = SHARED_METHOD_NAME.find("fn mk").unwrap();
    let swapped = [
        &SHARED_METHOD_NAME[..qa],
        &SHARED_METHOD_NAME[pa..end],
        &SHARED_METHOD_NAME[qa..pa],
        &SHARED_METHOD_NAME[end..],
    ]
    .concat();
    for (stem, src) in [("qa_first", SHARED_METHOD_NAME), ("pa_first", &swapped)] {
        let file = dir.join(format!("{stem}.vyrn"));
        std::fs::write(&file, common::with_imports(src)).unwrap();
        let run = Command::new(env!("CARGO_BIN_EXE_vyrn"))
            .env("VYRN_LEAK_CHECK", "1")
            .arg("run")
            .arg(&file)
            .output()
            .expect("vyrn run");
        let audit = String::from_utf8_lossy(&run.stderr);
        assert_eq!(
            run.status.code(),
            Some(0),
            "{stem}: the free audit: {audit}"
        );
        assert_eq!(String::from_utf8_lossy(&run.stdout), "4\n5\n", "{stem}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

// A store into an owned place releases what the place held, and the release
// is the whole value's: a boxed payload's contents, an element, a String
// riding in a payload word. Each store below displaced a value whose heap
// the store's shallow snapshot never reached (record `m7-box`).
const DISPLACED: &str = r#"type R = { o: Option<Array<Int64>>, n: Int64 }
type A = { value: Array<String> }
type B = { value: Int64 }
type E = A | B

let mut g: Option<Array<Int64>> = None

fn main() -> Int64 {
    let mut o: Option<Array<Int64>> = Some([1, 2, 3])
    o = Some([7, 8, 9, 10])
    for i in [1, 2, 3] {
        o = Some([i, i])
    }
    let mut s: Option<String> = Some(1234567.toString())
    s = Some(7654321.toString())
    let mut e: E = A([1234567.toString()])
    e = A([7654321.toString()])
    e = B(3)
    let mut r: R = R { o: Some([1, 2, 3]), n: 1 }
    r = R { o: Some([4, 5]), n: 2 }
    r.o = Some([6])
    let mut a: Array<Option<Array<Int64>>> = [Some([1, 2, 3]), None]
    a[0] = Some([4, 5])
    let mut xs: Array<String> = [1234567.toString(), 7654321.toString()]
    xs = [99999.toString()]
    g = Some([1, 2, 3])
    g = Some([4, 5])
    return 0
}
"#;

#[test]
fn a_store_releases_the_whole_value_it_displaces() {
    let dir = std::env::temp_dir().join(format!("vyrn-displaced-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("displaced.vyrn");
    std::fs::write(&file, common::with_imports(&DISPLACED)).unwrap();
    let run = Command::new(env!("CARGO_BIN_EXE_vyrn"))
        .env("VYRN_LEAK_CHECK", "1")
        .arg("run")
        .arg(&file)
        .output()
        .expect("vyrn run");
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(
        run.status.code(),
        Some(0),
        "the free audit: {}",
        String::from_utf8_lossy(&run.stderr)
    );
}

// A store runs the declared `release` of the value it displaces, once per
// store, and the value's heap comes back (record `m7-box`).
const DECLARED: &str = r#"type Pool = { slots: Array<Int64>, taken: Int64 }

impl Owned for Pool {
    fn release(consume self) {
        print("released")
        let slots = consume self.slots
        drop slots
    }
}

fn main() -> Int64 {
    let mut q: Pool = Pool { slots: [1, 2], taken: 0 }
    q = Pool { slots: [3], taken: 0 }
    q = Pool { slots: [4, 5, 6], taken: 0 }
    print("end")
    return 0
}
import { print } from "std/io"
"#;

#[test]
fn a_store_runs_the_declared_release_of_what_it_displaces() {
    assert_eq!(
        audited_run("declared", DECLARED),
        (Some(0), "released\nreleased\nend\nreleased\n".to_string())
    );
}

// A type of numbers alone, such as a socket's, that says how it is released: its
// release runs wherever a value of it ends, as a part of a value without heap too.
const HANDLES: &str = r#"type Handle = { id: Int64 }

type Pair = { left: Handle, right: Handle }

impl Owned for Handle {
    fn release(consume self) {
        print("closed \{self.id}")
    }
}

fn main() -> Int64 {
    let pair = Pair { left: Handle { id: 1 }, right: Handle { id: 2 } }
    let many = [Handle { id: 3 }]
    let moved = Some(pair.left.id)
    let mut kept = Pair { left: Handle { id: 4 }, right: Handle { id: 5 } }
    kept.left = Handle { id: 6 }
    print("end \{many.length}")
    return 0
}
"#;

#[test]
fn a_part_that_is_a_number_runs_its_declared_release() {
    let (code, said) = audited_run("handles", HANDLES);
    let mut closed: Vec<&str> = said.lines().collect();
    assert_eq!((code, closed[0], closed[1]), (Some(0), "closed 4", "end 1"));
    closed.sort_unstable();
    let want = [
        "closed 1", "closed 2", "closed 3", "closed 4", "closed 5", "closed 6", "end 1",
    ];
    assert_eq!(closed, want);
}

// A payload binder read out of a scrutinee the frame owns, handed to a
// `consume` parameter, leaves a hole in the scrutinee, and the scrutinee's
// release walks around it (`vyxProcessElem` in `std/vyx.vyrn`). A miss is a
// double free, exit 134.
const PAYLOAD_DECLS: &str = r#"type Elem = { name: String, kids: Array<Int64>, at: Int64 }
type Text = { value: String }
type Node = Elem | Text

fn sum(xs: consume Array<Int64>) -> Int64 {
    let mut t = 0
    for x in xs {
        t = t + x
    }
    return t
}

fn size(n: consume Node) -> Int64 {
    return match n {
        Elem(a, b, c) => c,
        Text(s) => s.byteLength,
    }
}
"#;

/// Runs `body` after the declarations under the free audit, and returns the
/// exit code and output.
fn payload_run(stem: &str, body: &str) -> (Option<i32>, String) {
    audited_run(stem, &format!("{PAYLOAD_DECLS}\n{body}"))
}

/// One shared body reads each caller's constant from its hidden argument.
#[test]
fn a_shared_body_reads_each_callers_constant() {
    let src = r#"fn scaled<N: UInt32>(x: Int64) -> Int64 {
    let mut s = 0
    let mut i = 0
    while i < N {
        s = s + x
        i = i + 1
    }
    return s
}
fn main() -> Int64 {
    return scaled<3>(5) + scaled<4>(10)
}
"#;
    assert_eq!(audited_run("sharedconst", src), (Some(55), String::new()));
}

/// A shared body passes its own constant on to another, and to itself.
#[test]
fn a_shared_body_passes_its_constant_on() {
    let src = r#"fn scaled<N: UInt32>(x: Int64) -> Int64 {
    return x * N
}
fn down<N: UInt32>(k: Int64) -> Int64 {
    if k == 0 {
        return scaled<N>(1)
    }
    return down<N>(k - 1) + 1
}
fn main() -> Int64 {
    return down<4>(3) + down<7>(1)
}
"#;
    assert_eq!(audited_run("passedconst", src), (Some(15), String::new()));
}

/// Runs the program `src` under the free audit, and returns the exit code and
/// output.
fn audited_run(stem: &str, src: &str) -> (Option<i32>, String) {
    let dir = std::env::temp_dir().join(format!("vyrn-hole-{stem}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("m.vyrn");
    std::fs::write(&file, common::with_imports(src)).unwrap();
    let o = Command::new(env!("CARGO_BIN_EXE_vyrn"))
        .env("VYRN_LEAK_CHECK", "1")
        .arg("run")
        .arg(&file)
        .output()
        .expect("vyrn run");
    let _ = std::fs::remove_dir_all(&dir);
    let text =
        String::from_utf8_lossy(&o.stdout).replace('\r', "") + &String::from_utf8_lossy(&o.stderr);
    (o.status.code(), text)
}

#[test]
fn a_payload_handed_on_from_a_returned_match_is_released_once() {
    let body = r#"type One = { node: Node, k: Int64 }

fn process(n: consume Node) -> One {
    return match n {
        Elem(tag, kids, line) => One { node: Text("x"), k: sum(kids) + line },
        Text(s) => One { node: n, k: 0 },
    }
}

fn main() -> Int64 {
    print(process(Elem("a", [1, 2, 3], 4)).k)
    print(process(Text("b")).k)
    return 0
}
import { print } from "std/io"
"#;
    assert_eq!(payload_run("ret", body), (Some(0), "10\n0\n".to_string()));
}

#[test]
fn a_payload_handed_on_from_an_if_let_is_released_once() {
    let body = r#"fn process(n: consume Node) -> Int64 {
    if let Elem(tag, kids, line) = n {
        return sum(kids) + line
    }
    return size(n)
}

fn main() -> Int64 {
    print(process(Elem("a", [1, 2, 3], 4)))
    print(process(Text("bc")))
    return 0
}
import { print } from "std/io"
"#;
    assert_eq!(payload_run("iflet", body), (Some(0), "10\n2\n".to_string()));
}

/// #572: the scrutinee is a local the frame keeps, not a `consume`
/// parameter, and a literal takes the payload.
#[test]
fn a_payload_put_into_a_literal_from_a_kept_scrutinee_is_released_once() {
    let body = r#"fn heap(s: String) -> String {
    return s + "!"
}

fn g() -> Option<String> {
    let x: Option<String> = Some(heap("a"))
    if let Some(v) = x {
        return Some(v)
    }
    return None
}

fn main() -> Int64 {
    if let Some(s) = g() {
        print(s)
    }
    return 0
}
import { print } from "std/io"
"#;
    assert_eq!(payload_run("kept", body), (Some(0), "a!\n".to_string()));
}

#[test]
fn a_scrutinee_given_whole_on_one_arm_is_released_around_the_payload_on_the_other() {
    let body = r#"fn process(n: consume Node) -> Int64 {
    let mut t = 0
    match n {
        Elem(tag, kids, line) => {
            t = sum(kids) + line
        }
        Text(s) => {
            t = size(n)
        }
    }
    return t
}

fn main() -> Int64 {
    print(process(Elem("a", [1, 2, 3], 4)))
    print(process(Text("bc")))
    return 0
}
import { print } from "std/io"
"#;
    assert_eq!(payload_run("join", body), (Some(0), "10\n2\n".to_string()));
}

#[test]
fn a_payload_handed_on_one_edge_is_released_on_the_other() {
    let body = r#"fn process(n: consume Node, k: Int64) -> Int64 {
    let mut t = 0
    match n {
        Elem(tag, kids, line) => {
            if k > 0 {
                t = sum(kids) + line
            }
        }
        Text(s) => {
            t = size(n)
        }
    }
    return t
}

fn main() -> Int64 {
    print(process(Elem("a", [1, 2, 3], 4), 1))
    print(process(Elem("a", [1, 2, 3], 4), 0))
    print(process(Text("bc"), 0))
    return 0
}
import { print } from "std/io"
"#;
    assert_eq!(
        payload_run("edge", body),
        (Some(0), "10\n0\n2\n".to_string())
    );
}

// A `for` whose elements each leave through the loop variable frees its
// buffer alone; a `return` or a `break` out of it releases the elements no
// turn reached first.
#[test]
fn a_for_that_leaves_early_releases_the_elements_it_never_reached() {
    let body = r#"type Rec = { name: String, k: Int64 }

fn mk(n: Int64) -> Array<Rec> {
    let mut out: Array<Rec> = []
    let mut i = 0
    while i < n {
        out.push(Rec { name: "r" + i.toString(), k: i })
        i = i + 1
    }
    return out
}

fn first(n: Int64) -> Option<Rec> {
    for x in mk(n) {
        return Some(x)
    }
    return None
}

fn until(n: Int64, stop: Int64) -> Int64 {
    let xs = mk(n)
    let mut keep: Array<Rec> = []
    for x in consume xs {
        if x.k == stop {
            break
        }
        keep.push(x)
    }
    return keep.length
}

fn main() -> Int64 {
    if let Some(r) = first(3) {
        print(r.name)
    }
    print(until(4, 1))
    print(until(2, 5))
    return 0
}
import { print } from "std/io"
"#;
    assert_eq!(
        payload_run("forexit", body),
        (Some(0), "r0\n1\n2\n".to_string())
    );
}

// A loop over `consume g` hands `g` on, so the outer turn of a consume loop
// owns its element and the inner loop takes it, a `break` included.
#[test]
fn a_consume_loop_takes_the_variable_of_an_outer_consume_loop() {
    let src = r#"fn main() -> Int64 {
    let mut groups: Array<Array<String>> = []
    groups.push(["a".copy(), "b".copy()])
    groups.push(["cc".copy(), "d".copy()])
    let mut n = 0
    for g in consume groups {
        for x in consume g {
            if x.byteLength > 1 {
                n = n + 10
                drop x
                break
            }
            n = n + 1
            drop x
        }
    }
    print(n)
    return 0
}
import { print } from "std/io"
"#;
    assert_eq!(
        audited_run("nestedconsume", src),
        (Some(0), "12\n".to_string())
    );
}

// A removal hands back what it took out, and a statement that discards it is
// no site that reads it, so a popped record's box is released.
#[test]
fn a_discarded_removal_releases_what_it_took_out() {
    let body = r#"type Q = { k: Int64 }

fn main() -> Int64 {
    let mut qs: Array<Q> = [Q { k: 1 }, Q { k: 2 }, Q { k: 3 }]
    let mut i = 0
    while i < 2 {
        qs.pop()
        i = i + 1
    }
    print(qs.length)
    return 0
}
import { print } from "std/io"
"#;
    assert_eq!(
        payload_run("discardpop", body),
        (Some(0), "1\n".to_string())
    );
}

// A generic release that takes a field of a generic declared release type and
// never drops it: the kernel places that release inside the body, and the
// placer lowers a second time to build it (record `m7-slotrel`). The field
// is freed.
#[test]
fn a_generic_release_placed_inside_a_generic_release_is_freed() {
    shape_runs_clean("a-generic-release-placed-inside-a-generic-release", "6\n");
}

// A map literal whose values are layouts: a repeated key, a record with a
// String field, and a nested array (record `m7-fieldmap`).
#[test]
fn a_map_literal_of_layout_values_is_freed() {
    shape_runs_clean("a-map-literal-of-layout-values-the-rows-carry", "720323\n");
}

// A record and an enum as a map's key, stored over and looked up
// (record `m7-mapkey2`).
#[test]
fn a_map_keyed_by_a_record_or_an_enum_is_freed() {
    shape_runs_clean(
        "a-map-keyed-by-a-record-or-an-enum-the-rows-carry",
        "622327\n",
    );
}

// A record and an enum key with String values, released and copied. Freeing
// the packed key bytes as String pointers traps (#508).
#[test]
fn a_map_of_a_packed_key_and_a_string_value_is_freed() {
    shape_runs_clean("a-map-of-a-packed-key-and-a-string-value", "22321\n");
}

// A capturing lambda literal handed to an alias `fn` parameter and to a
// `consume fn` parameter (record `m7-lamval`).
#[test]
fn a_capturing_lambda_handed_on_as_a_value_is_freed() {
    shape_runs_clean("a-capturing-lambda-handed-to-a-call-as-a-value", "415\n");
}

// A named function at a `consume fn` parameter holds nothing to release, here
// or where the parameter is handed on (witness C:/t/gf/w5: check passed and
// build found no lowering for the body).
#[test]
fn a_named_function_at_a_consume_fn_parameter_lowers() {
    let src = "fn three() -> Int64 { return 3 }\n\
               fn take(f: consume fn() -> Int64) -> Int64 { return f() }\n\
               fn via(g: consume fn() -> Int64) -> Int64 { return take(g) + 1 }\n\
               fn vyrnTestMain() -> Int64 { return take(three) * 10 + via(three) }\n";
    runs_clean("a-named-function-at-a-consume-fn-parameter", src, "34\n");
}

// A capturing lambda handed from one `consume fn` parameter to another moves
// with its capture block: called, stored in module state, handed on again and
// returned, it is released once (witness C:/t/f5/patches k5, l2: a trap).
#[test]
fn a_capturing_lambda_handed_between_consume_fn_parameters_is_freed() {
    let src = "let mut hooks: Array<fn() -> Unit> = []\n\
               fn take(f: consume fn() -> Unit) { f() }\n\
               fn keep(f: consume fn() -> Unit) { hooks.push(f) }\n\
               fn back(f: consume fn() -> Unit) -> fn() -> Unit { return f }\n\
               fn via(cb: consume fn() -> Unit) { take(cb) }\n\
               fn mid(cb: consume fn() -> Unit) { via(cb) }\n\
               fn store(cb: consume fn() -> Unit) { keep(cb) }\n\
               fn again(cb: consume fn() -> Unit) { let g = back(cb)\n g() }\n\
               fn vyrnTestMain() -> Int64 {\n\
                 let s = \"s\".copy()\n\
                 via(() -> print(s))\n\
                 mid(() -> print(s))\n\
                 store(() -> print(s))\n\
                 for h in hooks { h() }\n\
                 again(() -> print(s))\n\
                 return 0\n\
               }\nimport { print } from \"std/io\"\n";
    runs_clean(
        "a-capturing-lambda-handed-between-consume-fn-parameters",
        src,
        "s\ns\ns\ns\n0\n",
    );
}

// A capturing lambda at a `read` fn parameter, read by a `let` alias, by one
// that an early `return` leaves, and by a lambda that captures it, is made
// and released once each (fnsweep fv.r.local.lam, fv.r.exit.lam,
// fv.r.hof.lam: no lowering).
#[test]
fn a_capturing_lambda_read_through_an_alias_or_a_capture_is_freed() {
    let src = "fn each(f: fn(Int64) -> Unit) { f(1) }\n\
               fn alias(p: fn() -> Unit) { let g = p\n g() }\n\
               fn early(p: fn() -> Unit, n: Int64) { let g = p\n if n > 1 { return }\n g() }\n\
               fn wrap(p: fn() -> Unit) { each(x -> p()) }\n\
               fn vyrnTestMain() -> Int64 {\n\
                 let s = \"s\".copy()\n\
                 alias(() -> print(s))\n\
                 early(() -> print(s), 1)\n\
                 early(() -> print(s), 2)\n\
                 wrap(() -> print(s))\n\
                 return 0\n\
               }\nimport { print } from \"std/io\"\n";
    runs_clean(
        "a-capturing-lambda-read-through-an-alias-or-a-capture",
        src,
        "s\ns\ns\n0\n",
    );
}

// A lambda that captures a fn value and hands it to a function, itself handed
// to a std function, calls through the value it captured (fnsweep
// fv.c.filter.nm: no lowering).
#[test]
fn a_lambda_handing_on_a_captured_fn_value_is_freed() {
    let src = "fn yes(f: fn() -> Unit) -> Bool { f()\n return true }\n\
               fn take(p: consume fn() -> Unit) -> Int64 {\n\
                 return [1, 2].filter(x -> yes(p)).length\n\
               }\n\
               fn vyrnTestMain() -> Int64 {\n\
                 let s = \"s\".copy()\n\
                 return take(() -> print(s))\n\
               }\nimport { print } from \"std/io\"\n";
    runs_clean("a-lambda-handing-on-a-captured-fn-value", src, "s\ns\n2\n");
}

// A stored function value may return a function value, alone or in a record it
// builds, and each value it returns is released.
#[test]
fn a_function_value_that_returns_one_is_freed() {
    let src = "type Button = { label: String, run: fn(Int64) -> Int64 }\n\
               type Page = { title: String, kids: Array<Button> }\n\
               let mut state: Int64 = 0\n\
               let mut make: fn() -> Page = () -> Page { title: \"none\", kids: [] }\n\
               fn add(n: Int64) -> Int64 { state = state + n\n return state }\n\
               fn page() -> Page {\n\
                 let k = state\n\
                 let name = \"p\\{k}\"\n\
                 return Page { title: name.copy(), kids: [Button { label: name, run: n -> add(n + k) }] }\n\
               }\n\
               fn show(v: consume fn() -> Page) { make = v }\n\
               fn joiner(by: String) -> fn(String) -> String { let end = by.copy()\n return s -> \"\\{s}\\{end}\" }\n\
               fn twice(f: fn(String) -> fn(String) -> String) -> String {\n\
                 let g = f(\"!\")\n\
                 return g(g(\"a\"))\n\
               }\n\
               fn vyrnTestMain() -> Int64 {\n\
                 show(page)\n\
                 let view = make.copy()\n\
                 let first = view()\n\
                 let run = first.kids[0].run.copy()\n\
                 print(run(3))\n\
                 print(view().title)\n\
                 print(twice(joiner))\n\
                 let makers: Array<fn(String) -> fn(String) -> String> = [joiner]\n\
                 let make = makers[0].copy()\n\
                 let end = make(\"?\")\n\
                 print(end(\"b\"))\n\
                 return 0\n\
               }\nimport { print } from \"std/io\"\n";
    runs_clean(
        "a-function-value-that-returns-one",
        src,
        "3\np3\na!!\nb?\n0\n",
    );
}

// A `consume` parameter of a generic instance and of a higher-order instance,
// a stored value at a `consume fn` parameter among them (record `m7-lamval`).
#[test]
fn a_consume_parameter_of_an_instance_is_freed() {
    shape_runs_clean("a-consume-parameter-of-an-instance", "462\n");
}

// A stored function value passed to a higher-order function, and passed on
// (record `m7-fnval2`).
#[test]
fn a_stored_function_value_passed_on_is_freed() {
    shape_runs_clean(
        "a-stored-function-value-passed-to-a-higher-order-function",
        "0\n4\n321353\n",
    );
}

// An element store whose value copies a sibling element releases the element
// it displaces (record `0125-m8-generic-heap`).
#[test]
fn an_element_stored_from_a_copy_of_its_sibling_is_released() {
    shape_runs_clean("an-element-stored-from-a-copy-of-its-sibling", "11\n");
}

// A store releases the value it overwrites at every depth, including where the
// index or the value names the container (witness: base leaked 3 blocks).
#[test]
fn an_overwritten_value_is_released_at_every_depth() {
    shape_runs_clean("an-overwritten-value-is-released-at-every-depth", "30\n");
}

// Every accepted form of an element stored from an element, and the
// write-backs beside it, under the free audit (`r52` is the refused form).
#[test]
fn an_element_stored_from_an_element_is_a_copy() {
    shape_runs_clean("an-element-stored-from-an-element-is-a-copy", "1132\n");
}

// A `mut` name that owns its value is rebound to a borrow by a copy, and the
// store releases the old value (witness: base leaked 1 block per name).
#[test]
fn a_name_rebound_to_a_borrow_keeps_its_copy() {
    shape_runs_clean("a-name-rebound-to-a-borrow-keeps-its-copy", "2015\n");
}

// A store into a `modify` parameter name releases the value the slot held
// (witness: base leaked 1 block per store).
#[test]
fn a_store_into_a_modify_parameter_releases_the_old_value() {
    shape_runs_clean(
        "a-store-into-a-modify-parameter-releases-the-old-value",
        "33\n",
    );
}

// A borrow stored into a `modify` parameter name is stored as a copy (witness:
// base double freed the element).
#[test]
fn a_borrow_stored_into_a_modify_parameter_is_a_copy() {
    shape_runs_clean("a-borrow-stored-into-a-modify-parameter-is-a-copy", "20\n");
}

// A `pop` of an array of two-word elements carries the element in the
// `Option`'s two payload words (witness: base refused it, "no lowering for an
// Option of a two-word payload").
#[test]
fn a_pop_of_a_two_word_element_runs() {
    shape_runs_clean("an-option-of-a-two-word-payload-is-popped", "3270\n");
}

// A removal through a user container's element shrinks the array its `atSet`
// yields (witness: base passed `check` and failed to build, "no lowering for
// the body ... the core did not state").
#[test]
fn a_removal_through_a_user_container_element_runs() {
    shape_runs_clean("a-removal-through-a-user-container-element", "221241424\n");
}

#[test]
fn a_for_over_a_user_container_in_a_field_runs() {
    shape_runs_clean(
        "a-for-over-a-user-container-read-from-a-field",
        "9
",
    );
}

#[test]
fn a_move_in_the_right_operand_of_a_short_circuit_runs() {
    shape_runs_clean("a-move-in-the-right-operand-of-a-short-circuit", "1011\n");
}

#[test]
fn a_drop_on_a_path_that_took_no_part_runs() {
    shape_runs_clean("a-drop-on-a-path-that-took-no-part", "30\n");
}

#[test]
fn a_push_in_a_braceless_match_arm_runs() {
    shape_runs_clean("a-push-in-a-braceless-match-arm", "22\n");
}

/// Runs the shape `stem` of `tests/shapes/` under the free audit, and asserts
/// it prints `want`, exits 0 and prints nothing on stderr.
fn shape_runs_clean(stem: &str, want: &str) {
    let shape = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/shapes/{stem}.vyrn"));
    runs_clean(stem, &std::fs::read_to_string(shape).unwrap(), want);
}

/// Runs `src`, a module with `vyrnTestMain`, as [`shape_runs_clean`] does.
fn runs_clean(stem: &str, src: &str, want: &str) {
    let src = src.to_string()
        + "
fn main() -> Int64 { print(vyrnTestMain().toString()) return 0 }
import { print } from \"std/io\"\n";
    let dir = std::env::temp_dir().join(format!("vyrn-shape-{stem}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("m.vyrn");
    std::fs::write(&file, common::with_imports(&src)).unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_vyrn"));
    cmd.env("VYRN_LEAK_CHECK", "1").arg("run").arg(&file);
    let run = cmd.output().expect("vyrn run");
    let got = (
        run.status.code(),
        String::from_utf8_lossy(&run.stdout).to_string(),
        String::from_utf8_lossy(&run.stderr).to_string(),
    );
    assert_eq!(got, (Some(0), want.to_string(), String::new()));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A must-use element moves through `replace`, `sortBy` and `Slots` without a
/// copy: each comes back to the caller owned, and each is disposed of once.
#[test]
fn a_must_use_element_is_replaced_sorted_and_removed_by_moves() {
    let src = r#"import { Slots } from "std/collections/slots"

type Txn = { label: String, n: Int64 }

impl MustUse for Txn {}

fn txn(label: String, n: Int64) -> Txn {
    return Txn { label: label.copy(), n: n }
}

fn vyrnTestMain() -> Int64 {
    let mut ts: Array<Txn> = []
    ts.push(txn("a", 3))
    ts.push(txn("b", 1))
    let old = ts.replace(0, txn("c", 2))
    let mut total = old.n
    drop old
    let up = ts.sortBy((t) -> t.n)
    total = total * 10 + up[0].n
    drop up
    let mut s: Slots<Txn> = Slots.new()
    let h = s.insert(ts.swapRemove(0))
    match s.remove(h) {
        Some(t) => {
            total = total * 10 + t.n
            drop t
        }
        None => {}
    }
    drop s
    drop ts
    return total
}
"#;
    runs_clean("mustusemoves", src, "312\n");
}

// A removal from a map held in a record field takes the field's place as its
// receiver (record `0125-m7-mapleak`).
#[test]
fn a_removal_from_a_map_field_releases_the_entry() {
    let body = r#"type H = { n: Int64, m: Map<String, String> }

fn names() -> Map<String, String> {
    let mut m: Map<String, String> = [:]
    m["a"] = "x"
    m["b"] = "y"
    return m
}

fn main() -> Int64 {
    let mut h = H { n: 1, m: names() }
    let gone = h.m.remove("a")
    h.m.remove("c")
    print(gone)
    print(h.m.length)
    return 0
}
import { print } from "std/io"
"#;
    assert_eq!(
        payload_run("mapfield", body),
        (Some(0), "true\n1\n".to_string())
    );
}

// A stream hands each element it yields to the turn that pulls it, and its
// release gives back the elements no turn reached (#565): a loop that reads
// its element, a `break` mid-stream, a record element, `merge` at `String`,
// and a stream closed unread.
#[test]
fn a_stream_releases_each_element_once() {
    let src = r#"import { fromArray, merge } from "std/stream"

type R = { name: String, n: Int64 }

fn heap(s: String) -> String {
    return s + "!"
}

fn main() -> Int64 {
    let ws: Array<String> = [heap("a"), heap("bb")]
    let mut n = 0
    for x in fromArray(ws) {
        n = n + x.byteLength
    }
    let more: Array<String> = [heap("a"), heap("bb"), heap("ccc")]
    for x in fromArray(more) {
        if n > 5 {
            break
        }
        n = n + x.byteLength
    }
    let rs: Array<R> = [R { name: heap("a"), n: 1 }, R { name: heap("bb"), n: 2 }]
    for r in fromArray(rs) {
        n = n + r.name.byteLength + r.n
    }
    let a: Array<String> = [heap("a"), heap("bb")]
    let b: Array<String> = [heap("ccc")]
    for x in merge(fromArray(a), fromArray(b)) {
        n = n + x.byteLength
    }
    let unread: Array<String> = [heap("a")]
    close(fromArray(unread))
    print(n)
    return 0
}
import { print } from "std/io"
"#;
    assert_eq!(audited_run("stream", src), (Some(0), "24\n".to_string()));
}

/// #469: `consume g.f` of module state binds a borrow, as `consume g` does.
/// The field stays in module state, and the audited teardown frees it once.
#[test]
fn a_prefix_consume_of_module_state_binds_a_borrow() {
    let src = r#"type S = { keys: Array<String>, n: Int64 }
let mut g: S = S { keys: [], n: 0 }

fn take() -> Int64 {
    let t = consume g.keys
    return t.length
}

fn main() -> Int64 {
    g.keys.push("x")
    print(take())
    return 0
}
import { print } from "std/io"
"#;
    assert_eq!(audited_run("statetake", src), (Some(0), "1\n".to_string()));
}

/// A Unit element has no bytes: a `map` to a Unit lambda builds, and its
/// array holds a length and nothing else.
#[test]
fn an_array_of_unit_builds_and_runs() {
    let src = r#"fn named() {
    print("nm")
}

fn take(p: fn() -> Unit) {
    let r = [1].map(x -> p())
    print(r.length.toString())
}

fn main() -> Int64 {
    take(named)
    return 0
}
import { print } from "std/io"
"#;
    assert_eq!(
        audited_run("unitarray", src),
        (Some(0), "nm\n1\n".to_string())
    );
}

/// A Unit payload's word is 0 and is never boxed, so `Some` of a Unit call
/// builds and its match frees nothing.
#[test]
fn a_unit_payload_builds_and_runs() {
    let src = r#"fn named() {
    print("nm")
}

fn mk() -> Option<Unit> {
    return Some(named())
}

fn main() -> Int64 {
    match mk() {
        Some(v) => print("some"),
        None => print("none"),
    }
    return 0
}
import { print } from "std/io"
"#;
    assert_eq!(
        audited_run("unitpayload", src),
        (Some(0), "nm\nsome\n".to_string())
    );
}

/// A Unit parameter is one unread word at every call: declared, a generic
/// instance, a forked task, a stored `fn`, a lambda and a waiting function.
#[test]
fn a_unit_parameter_is_one_unread_word() {
    let shapes = [
        ("declared", "fn f(u: Unit, n: Int64) -> Int64 {\n    return n\n}\nfn main() -> Int64 {\n    print(f(named(), 3))\n    return 0\n}\nimport { print } from \"std/io\"\n"),
        ("generic", "fn g<T>(x: T, n: Int64) -> Int64 {\n    return n\n}\nfn main() -> Int64 {\n    print(g(named(), 3))\n    return 0\n}\nimport { print } from \"std/io\"\n"),
        ("fork", "import { Duration } from \"std/time/duration\"\nimport { sleep, join } from \"std/task\"\nfn w(u: Unit, n: Int64) -> Int64 {\n    await sleep(Duration.millis(1))\n    return n\n}\nfn main() -> Int64 {\n    let t = fork w(named(), 3)\n    print(await join(t))\n    return 0\n}\nimport { print } from \"std/io\"\n"),
        ("stored", "fn f(u: Unit) -> Int64 {\n    return 3\n}\nfn call(g: fn(Unit) -> Int64) -> Int64 {\n    return g(named())\n}\nfn main() -> Int64 {\n    print(call(f))\n    return 0\n}\nimport { print } from \"std/io\"\n"),
        ("lambda", "fn call(g: fn(Unit) -> Int64) -> Int64 {\n    return g(named())\n}\nfn main() -> Int64 {\n    let k = 2\n    print(call(u -> k + 1))\n    return 0\n}\nimport { print } from \"std/io\"\n"),
        ("waits", "import { Duration } from \"std/time/duration\"\nimport { sleep } from \"std/task\"\nfn w(u: Unit, n: Int64) -> Int64 {\n    await sleep(Duration.millis(1))\n    return n\n}\nfn main() -> Int64 {\n    print(await w(named(), 3))\n    return 0\n}\nimport { print } from \"std/io\"\n"),
    ];
    for (stem, body) in shapes {
        let src = format!(
            "fn named() {{\n    print(\"nm\")\n}}\n{body}\nimport {{ print }} from \"std/io\"\n"
        );
        let want = "nm\n3\n";
        assert_eq!(
            audited_run(&format!("unitparam{stem}"), &src),
            (Some(0), want.to_string()),
            "{stem}"
        );
    }
}

/// #468: a store into a place a `consume` left a hole in releases what the
/// place still holds, around the hole: the field itself (nothing), a record
/// around the field, and the whole binding. The new value is whole, so the
/// binding's final release frees all of it.
#[test]
fn a_store_over_a_hole_releases_around_it() {
    let src = r#"type R = { value: Array<Int64>, err: String }
type In = { xs: Array<Int64>, s: String }
type Outer = { inner: In, n: Int64 }

fn keep(xs: consume Array<Int64>) -> Int64 {
    return xs.length
}

fn field(k: Int64) -> Int64 {
    let mut r = R { value: [k, k], err: "" }
    let t = consume r.value
    r.value = [k]
    return keep(t) + r.value.length
}

fn around(k: Int64) -> Int64 {
    let mut r = Outer { inner: In { xs: [k, k], s: "a" + "b" }, n: 0 }
    let t = consume r.inner.xs
    r.inner = In { xs: [k], s: "c" + "d" }
    return keep(t) + r.inner.xs.length
}

fn whole(k: Int64) -> Int64 {
    let mut r = R { value: [k, k], err: "e" + "f" }
    let t = consume r.value
    r = R { value: [k], err: "g" + "h" }
    return keep(t) + r.value.length
}

fn main() -> Int64 {
    print(field(3))
    print(around(3))
    print(whole(3))
    return 0
}
import { print } from "std/io"
"#;
    assert_eq!(
        audited_run("storehole", src),
        (Some(0), "3\n3\n3\n".to_string())
    );
}

/// #463: `m[k]` of a boxed value (a wide aggregate, a nested `Option`, a
/// vector) points into the map's buffer, so no box is allocated for a `let`,
/// a `match` or an `if let` to free.
#[test]
fn a_map_key_read_allocates_no_box() {
    let src = r#"fn main() -> Int64 {
    let mut m: Map<String, Array<Int64>> = [:]
    m["a"] = [1, 2]
    let o = m["a"]
    if let Some(xs) = o {
        print(xs.length)
    }
    match m["a"] {
        Some(xs) => print(xs.length),
        None => print(0),
    }
    let mut n: Map<String, Option<Int64>> = [:]
    n["a"] = Some(3)
    let p = n["a"]
    if let Some(q) = p {
        if let Some(x) = q {
            print(x)
        }
    }
    let mut v: Map<String, Simd<Float32, 4>> = [:]
    v["a"] = Simd<Float32, 4>.splat(1.0)
    if let Some(x) = v["a"] {
        print(x.lane(3))
    }
    return 0
}
import { print } from "std/io"
"#;
    assert_eq!(
        audited_run("mapbox", src),
        (Some(0), "2\n2\n3\n1.0\n".to_string())
    );
}

/// A `let` of whole module state, with or without `consume`, binds a borrow
/// of the global: nothing may take module state, so the name reads it in
/// place and the teardown frees it once.
#[test]
fn a_let_of_whole_module_state_reads_it_in_place() {
    let src = r#"let mut h: Array<String> = []

fn plain() -> Int64 {
    let t = h
    return t.length
}

fn taken() -> Int64 {
    let t = consume h
    return t.length
}

fn main() -> Int64 {
    h.push("x")
    print(plain() + taken())
    return 0
}
import { print } from "std/io"
"#;
    assert_eq!(audited_run("stateread", src), (Some(0), "2\n".to_string()));
}

/// A join arm that yields a name bound outside the construct moves it, and
/// the edges that do not yield it release it at the join: into another
/// binding, into the name itself (#456), on both edges.
#[test]
fn a_join_arm_that_yields_an_outer_name_moves_it() {
    let src = r#"fn intoOther(c: Bool) -> Int64 {
    let st = "a" + "b"
    let rel = if c { st } else { "c" + "/" }
    return rel.byteLength
}

fn fromOther(c: Bool) -> Int64 {
    let mut xs: Array<Int64> = [1]
    let ys: Array<Int64> = [5, 6]
    xs = if c { ys } else { xs }
    return xs.length
}

fn viaMatch(o: Option<Int64>) -> Int64 {
    let mut xs: Array<Int64> = [1]
    xs = match o { Some(k) => xs.push(k), None => xs }
    return xs.length
}

fn inLoop(n: Int64) -> Int64 {
    let mut xs: Array<Int64> = [1]
    let mut i = 0
    while i < n {
        xs = if i % 2 == 0 { xs.push(i) } else { xs }
        i = i + 1
    }
    return xs.length
}

fn main() -> Int64 {
    print(intoOther(true) + intoOther(false))
    print(fromOther(true) + fromOther(false))
    print(viaMatch(Some(2)) + viaMatch(None))
    print(inLoop(5))
    return 0
}
import { print } from "std/io"
"#;
    assert_eq!(
        audited_run("joinmove", src),
        (Some(0), "4\n3\n3\n4\n".to_string())
    );
}

// A part read as a statement takes nothing: the part stays in its place, and
// an unnamed receiver is released whole. A take there leaks the part, and a
// hole under an element makes the container's release skip that field in
// every element.
#[test]
fn a_part_read_as_a_statement_takes_nothing() {
    let src = r#"type In = { s: String }
type R = { s: String, n: In }

fn mk() -> R { return R { s: "a".copy(), n: In { s: "b".copy() } } }
fn mks() -> Array<R> { return [mk(), mk()] }

fn main() -> Int64 {
    let r = mk()
    let mut xs = [mk(), mk(), mk()]
    let ss = ["c".copy(), "d".copy()]
    r.s
    r.n.s
    xs[0].s
    xs[1].n
    ss[0]
    mk().s
    mks()[1].n.s
    for i in [1, 2] {
        xs[2].s
    }
    xs[0].s = "z".copy()
    print(r.s + xs[0].s + xs[1].n.s + ss[0])
    return 0
}
import { print } from "std/io"
"#;
    assert_eq!(audited_run("part", src), (Some(0), "azbc\n".to_string()));
}

// A statement's value is released where the statement ends, whatever made it:
// a builtin, an operator, a constructor, a literal, a call, a name, a take.
#[test]
fn a_statement_releases_its_value() {
    let src = r#"type R = { s: String }

fn mk() -> String { return "a".copy() }

fn main() -> Int64 {
    let s = "a".copy()
    let t = "b".copy()
    "c".copy()
    s + "d"
    Some(mk())
    R { s: mk() }
    mk()
    s
    consume t
    return 0
}
"#;
    assert_eq!(audited_run("discard", src), (Some(0), String::new()));
}

// A key read's temporary is released after the read, where a `let` binds a
// borrow of the entry.
#[test]
fn a_key_read_releases_its_key() {
    let src = r#"fn main() -> Int64 {
    let m: Map<String, String> = ["k": "v".copy()]
    let x = m["k".copy()]
    print(x ?? "none")
    return 0
}
import { print } from "std/io"
"#;
    assert_eq!(audited_run("key", src), (Some(0), "v\n".to_string()));
}

// A map read as a statement reads nothing out of the map: the receiver's
// checks run, an unnamed receiver and a key temporary are released.
#[test]
fn a_key_read_as_a_statement_takes_nothing() {
    let src = r#"type R = { m: Map<String, String> }

fn mk() -> Map<String, String> { return ["k": "w".copy()] }

fn main() -> Int64 {
    let m: Map<String, String> = ["k": "v".copy()]
    let n: Map<String, Int64> = ["k": 1]
    let xs: Array<Map<String, String>> = [["k": "x".copy()]]
    let r = R { m: ["k": "y".copy()] }
    m["k"]
    n["k"]
    mk()["k"]
    xs[0]["k"]
    r.m["k"]
    m["k".copy()]
    print(m["k"] ?? "none")
    return 0
}
import { print } from "std/io"
"#;
    assert_eq!(audited_run("keystmt", src), (Some(0), "v\n".to_string()));
}

// A discarded key read keeps its receiver's index check.
#[test]
fn a_key_read_as_a_statement_checks_its_receiver() {
    let src = r#"fn main() -> Int64 {
    let xs: Array<Map<String, String>> = [["k": "x".copy()]]
    xs[1]["k"]
    return 0
}
"#;
    let (code, text) = audited_run("keytrap", src);
    assert_eq!(code, Some(1));
    assert!(text.contains("array index 1 out of bounds"), "{text}");
}

// A `let` of a nested field of a call's result takes the field; the receiver
// is released around the whole path.
#[test]
fn a_let_takes_a_nested_field_of_a_call() {
    let src = r#"type Q = { s: String }
type R = { s: String, q: Q }

fn mk() -> R { return R { s: "a".copy(), q: Q { s: "c".copy() } } }

fn main() -> Int64 {
    let t = mk().q.s
    print(t)
    return 0
}
import { print } from "std/io"
"#;
    assert_eq!(audited_run("nested", src), (Some(0), "c\n".to_string()));
}

// A heap field under an element of a call's result is copied, as the element
// is (#537); the result is released whole.
#[test]
fn a_field_of_an_element_of_a_call_is_copied() {
    let src = r#"type R = { s: String, n: Int64 }
type H = { s: String }

fn mk() -> Array<R> { return [R { s: "a".copy(), n: 1 }, R { s: "b".copy(), n: 2 }] }

fn first() -> String { return mk()[0].s }

fn eat(s: consume String) -> Int64 {
    print(s)
    return 1
}

fn main() -> Int64 {
    let t = mk()[1].s
    let mut h = H { s: "z".copy() }
    h.s = mk()[0].s
    let u = first()
    let k = eat(mk()[1].s)
    print(t + h.s + u)
    print(k)
    return 0
}
import { print } from "std/io"
"#;
    assert_eq!(
        audited_run("elemfield", src),
        (Some(0), "b\nbaa\n1\n".to_string())
    );
}

// An element of a call's result whose type has `impl Copy` is copied by the
// impl (here it adds 100 to `taken`) where it is taken: in a `let`, a
// `return`, a `consume` argument and a store. A field under one stays a
// borrow, as does a scrutinee.
#[test]
fn a_copy_element_of_a_call_is_copied_by_its_impl() {
    let src = r#"type Pool = { slots: Array<Int64>, taken: Int64 }
type Holder = { pool: Pool }

impl Copy for Pool {
    fn copy(self) -> Pool {
        let mut out: Array<Int64> = []
        for s in self.slots {
            out.push(s)
        }
        return Pool { slots: out, taken: self.taken + 100 }
    }
}

fn mk() -> Array<Pool> { return [Pool { slots: [1, 2], taken: 1 }, Pool { slots: [3], taken: 2 }] }

fn eat(p: consume Pool) -> Int64 { return p.taken }

fn first() -> Pool { return mk()[0] }

fn main() -> Int64 {
    let a = mk()[1]
    let mut h = Holder { pool: Pool { slots: [], taken: 0 } }
    h.pool = mk()[0]
    print(a.taken)
    print(h.pool.taken)
    print(eat(mk()[0]))
    print(first().taken)
    return 0
}
import { print } from "std/io"
"#;
    assert_eq!(
        audited_run("copypart", src),
        (Some(0), "102\n101\n101\n101\n".to_string())
    );
}

// A copy calls the `impl Copy` of each part of the value that has one (here it
// adds 100 to `id`), at any depth, and each value it makes is released once.
#[test]
fn a_copy_calls_the_impl_of_each_part() {
    let src = r#"type R = { id: Int64, s: String }

impl Owned for R {
    fn release(consume self) {
        live = live - 1
    }
}

impl Copy for R {
    fn copy(self) -> R {
        return made(self.id + 100, "\{self.s}+")
    }
}

let mut live = 0

fn made(id: Int64, s: String) -> R {
    live = live + 1
    return R { id: id, s: s.copy() }
}

type Id = { n: Int64 }

impl Copy for Id {
    fn copy(self) -> Id { return Id { n: self.n + 1 } }
}

type Held<T> = { v: T }

impl<T> Copy for Held<T> {
    fn copy(self) -> Held<T> {
        print("held")
        return Held { v: self.v.copy() }
    }
}

type Deep = { h: Held<Int64>, t: Held<String>, id: Id }
type Hall = { r: R, t: String }
type Wall = { kind: "wall", w: String, r: R, o: Option<Id> }
type Side = Hall | Id | Wall
type Tree<A> = Nil | Node<A>
type Nil = {}
type Node<A> = { v: A, l: Tree<A>, r: Tree<A> }

impl Copy for Wall {
    fn copy(self) -> Wall {
        return Wall { kind: "wall", w: "\{self.kind} \{self.w}", r: self.r.copy(), o: None }
    }
}

fn sum(t: Tree<Id>) -> Int64 {
    return match t { Nil => 0, Node { v, l, r } => v.n + sum(l) + sum(r) }
}

fn say(s: Side) {
    match s {
        Hall { r, t } => print("hall \{r.id} \{t}"),
        Id { n } => print("id \{n}"),
        Wall { w, r, o } => print("\{w} \{r.id} \{o == None}"),
    }
}

fn width(h: Hall) -> Int64 { return h.r.id }

fn keep(h: consume Hall) -> fn() -> Int64 { return () -> width(h) }

fn twice<T>(x: T) -> T { return x.copy() }

fn again(f: fn() -> Int64) -> Int64 {
    let g = f.copy()
    return g()
}

fn parts() {
    let h = Hall { r: made(1, "a"), t: "t" }
    let g = h.copy()
    print("\{g.r.id} \{g.r.s} \{g.t} \{h.r.id}")
    let xs = [made(2, "b"), made(3, "c")]
    let ys = xs.copy()
    print("\{ys[0].id} \{ys[1].s}")
    let mut zs: Array<R> = [made(9, "z")]
    zs.copyFrom(xs)
    print("\{zs.length} \{zs[1].id}")
    let some = Some(made(4, "d")).copy()
    print(match some { Some(r) => r.id, None => 0 })
    let mut m: Map<String, R> = [:]
    m["k"] = made(5, "e")
    let n = m.copy()
    print(match n["k"] { Some(r) => r.id, None => 0 })
    print(twice(h).r.id)
    let deep = Deep { h: Held { v: 7 }, t: Held { v: "s" }, id: Id { n: 1 } }.copy()
    print("\{deep.h.v} \{deep.t.v} \{deep.id.n}")
    let sides: Array<Side> = [
        Hall { r: made(6, "f"), t: "u" },
        Id { n: 1 },
        Wall { kind: "wall", w: "w", r: made(7, "g"), o: Some(Id { n: 1 }) },
    ]
    for s in sides.copy() { say(s) }
    let nil: Tree<Id> = Nil {}
    let t: Tree<Id> = Node { v: Id { n: 10 }, l: Node { v: Id { n: 20 }, l: Nil {}, r: Nil {} }, r: nil }
    print("\{sum(t)} \{sum(t.copy())}")
    let f = keep(Hall { r: made(8, "h"), t: "" })
    let fs = [f]
    let gs = fs.copy()
    let k = gs[0]
    print(k())
    let words = Held { v: Id { n: 40 } }
    print(again(() -> words.v.n))
}

fn main() -> Int64 {
    parts()
    print(live)
    return 0
}
import { print } from "std/io"
"#;
    let want = "101 a+ t 1\n102 c+\n2 103\n104\n105\n101\nheld\nheld\n7 s 2\n\
                hall 106 u\nid 2\nwall w 107 true\n30 32\n208\nheld\nheld\n42\n0\n";
    assert_eq!(audited_run("copyparts", src), (Some(0), want.to_string()));
}

// A part of an array is copied as the whole is: what each element owns gets heap of its
// own, and a part with an `impl Copy` is copied by it, once.
#[test]
fn a_part_of_an_array_copies_what_each_element_owns() {
    let src = r#"import { print } from "std/io"

type Tag = { n: Int64, name: String }

impl Copy for Tag {
    fn copy(self) -> Tag {
        print("copy \{self.n}")
        return Tag { n: self.n + 100, name: self.name.copy() }
    }
}

type Held = { tag: Tag, more: Array<String> }
type Dot = {}
type Many = { xs: Array<Int64> }
type Shape = Dot | Many

fn part<T>(xs: Array<T>, from: Int64, to: Int64) -> Array<T> {
    return if 0 <= from && from <= to && to <= xs.length { xs.slice(from, to) } else { [] }
}

fn main() -> Int64 {
    let held = [
        Held { tag: Tag { n: 5, name: "x" }, more: ["p", "q\{1}"] },
        Held { tag: Tag { n: 6, name: "y" }, more: [] },
    ]
    let h = part(held, 0, 1)
    print("\{h.length} \{h[0].tag.n} \{h[0].more[1]} \{held[0].tag.n}")
    let mut words = ["one\{1}", "two", "three"]
    words = words.slice(1)
    words[0] = words[0] + "+"
    words.push("four")
    print(String.join(words, ","))
    words = part(words, 1, 1)
    words.push("again")
    print(String.join(words, ","))
    let shapes: Array<Shape> = [Dot {}, Many { xs: [1, 2, 3] }]
    for s in part(shapes, 0, 2) {
        print(match s { Dot => 0, Many { xs } => xs.length })
    }
    let maps = part([["k": "a"], ["j": "b\{2}"]], 1, 2)
    print(maps[0]["j"] ?? "none")
    let n = words.length
    let calls = [() -> n, () -> n + 1].slice(1)
    let call = calls[0]
    print(call())
    let b = "hello".bytes()
    print("\{b.slice(1, 3)[1]} \{b.slice(5).length} \{"".bytes().length}")
    return 0
}
"#;
    let want = "copy 5\n1 105 q1 5\ntwo+,three,four\nagain\n0\n3\nb2\n2\n108 0 0\n";
    assert_eq!(audited_run("copiedpart", src), (Some(0), want.to_string()));
}

// An array with no block takes the one it appends, and one with a block copies it: each
// block is freed once.
#[test]
fn an_array_takes_the_block_it_appends_or_copies_it() {
    let src = r#"import { print } from "std/io"
fn build(n: Int64) -> Array<String> {
    let mut out: Array<String> = []
    out.append(["a\{n}", "b"])
    out.append([])
    out.append(["c\{n}"])
    return out
}
fn main() -> Int64 {
    let mut xs: Array<String> = []
    xs.append([])
    print(xs.length)
    for i in 0..3 {
        xs.append(build(i))
        xs.push("p\{i}")
    }
    print(String.join(xs, " "))
    let mut kept = ["x\{1}"]
    let _ = kept.pop()
    kept.append(build(9))
    print(String.join(kept, " "))
    region {
        let mut r: Array<Int64> = []
        r.append([1, 2, 3])
        r.push(4)
        print(r.length)
    }
    let mut big: Array<Array<Int64>> = []
    big.append([[1], [2, 3]])
    big[0].append([7])
    print("\{big[0].length} \{big[1].length}")
    return 0
}
"#;
    let want = "0\na0 b c0 p0 a1 b c1 p1 a2 b c2 p2\na9 b c9\n4\n2 2\n";
    assert_eq!(audited_run("taken", src), (Some(0), want.to_string()));
}

// The bytes of the part are one `memory.copy`, which costs wasmtime one unit of fuel a byte.
// A turn of a loop for each element costs more than ten.
#[test]
fn a_part_of_an_array_is_copied_in_one_block() {
    let src = r#"import { print } from "std/io"
import { args } from "std/env"

fn main() -> Int64 {
    let xs = Array.filled(100000, UInt8(7))
    let end = if args().length > 0 { 100000 } else { 0 }
    print(xs.slice(0, end).length)
    return 0
}
"#;
    let dir = std::env::temp_dir().join(format!("vyrn-part-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (file, log) = (dir.join("m.vyrn"), dir.join("fuel"));
    std::fs::write(&file, src).unwrap();
    let spent = |args: &[&str]| -> u64 {
        let _ = std::fs::remove_file(&log);
        let o = Command::new(env!("CARGO_BIN_EXE_vyrn"))
            .env("VYRN_FUEL", &log)
            .arg("run")
            .arg(&file)
            .args(args)
            .output()
            .expect("vyrn run");
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        let row = std::fs::read_to_string(&log).expect("the fuel log");
        (row.trim().rsplit('\t').next())
            .and_then(|n| n.parse().ok())
            .expect("a count of fuel")
    };
    let (none, all) = (spent(&[]), spent(&["all"]));
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        all - none < 2 * 100_000,
        "{} units for 100000 bytes",
        all - none
    );
}

// `T: Copy` is met by every type the language copies, with no `impl Copy`.
#[test]
fn a_copy_bound_copies_any_type() {
    let src = r#"type Tree = { kids: Array<Tree>, n: Int64 }

fn twice<T: Copy>(x: T) -> (T, T) { return (x.copy(), x.copy()) }

fn again<T: Copy>(x: T) -> (T, T) { return twice(x) }

fn fill<T: Copy>(x: T, n: Int64) -> Array<T> {
    let mut out: Array<T> = []
    for _ in 0..n { out.push(x.copy()) }
    return out
}

type Odd = { n: Int64 }

impl Copy for Odd {
    fn copy(self) -> Odd { return Odd { n: self.n + 1 } }
}

fn main() -> Int64 {
    let k = "k\{4}"
    let t = again(Tree { kids: [Tree { kids: [], n: 2 }], n: 1 })
    let f = twice(() -> k.byteLength)
    let g = f.0
    let o = twice(Some("x\{k}"))
    let m = twice(["a": 1])
    let xs = fill((1, "b\{k}"), 3)
    print("\{t.1.kids[0].n} \{g()} \{o.0 ?? "-"} \{m.1["a"] ?? 0} \{xs[2].1} \{again(7).1}")
    let q = (Odd { n: 1 }, "q\{k}")::Copy.copy()
    print("\{q.0.n} \{q.1} \{k::Copy.copy()} \{Odd { n: 5 }::Copy.copy().n}")
    return 0
}
"#;
    let want = "2 2 xk4 1 bk4 7\n2 qk4 k4 6\n";
    assert_eq!(audited_run("copybound", src), (Some(0), want.to_string()));
}

// A generic record's `where` rule is checked wherever a value enters the type or a
// store changes it: a literal, a field, a `modify` argument, a plain record passed as
// one, a closure's result, and a copy by a part's own `impl Copy`. A decoder answers an
// `Issue` for it.
#[test]
fn a_generic_record_checks_its_rule() {
    let head = r#"type Two<T> = { a: T, n: Int64 } where small(n)

type Plain = { a: String, n: Int64 }

type Odd = { n: Int64 }

impl Copy for Odd {
    fn copy(self) -> Odd { return Odd { n: self.n + 1 } }
}

type Held<T> = { of: T, n: Int64 } where n <= 3

type Over<T> = { x: Odd, y: T } where x.n <= 3

fn small(n: Int64) -> Bool { return n <= 3 }

fn make<T>(a: consume T, n: Int64) -> Two<T> { return Two { a: a, n: n } }

fn nest<T>(a: consume T, n: Int64) -> Two<Two<T>> { return make(make(a, n), n) }

fn raise(n: modify Int64, by: Int64) { n = n + by }

fn read(t: Two<String>) -> Int64 { return t.n }

fn start() -> Int64 { return "ab".byteLength }
"#;
    let fails = [
        "let t = make(\"a\", start() + 2)",
        "let t = nest([1], start() + 2)",
        "let mut t = make([1], start())\n    t.n = start() + 2",
        "let mut t = make([1], start())\n    raise(t.n, start())",
        "let p = Plain { a: \"a\", n: start() + 2 }\n    let n = read(p)",
        "let p = Plain { a: \"a\", n: start() + 2 }\n    let t: Two<String> = p",
        "let f = (n: Int64) -> Two { a: \"a\", n: n }\n    let n = f(start() + 2).n",
        "let o = Over { x: Odd { n: start() + 1 }, y: 1 }\n    let c = o.copy()",
    ];
    for (k, body) in fails.iter().enumerate() {
        let src = format!(
            "{head}\nfn main() -> Int64 {{\n    print(\"runs\")\n    {body}\n    return 0\n}}\n"
        );
        let (code, said) = audited_run(&format!("rulefails{k}"), &src);
        let trapped = said.starts_with("runs\nerror: validation failed: `");
        assert!(code == Some(1) && trapped, "{body}\n{said}");
    }
    let holds = r#"fn main() -> Int64 {
    let mut t = make("a\{start()}", start())
    t.n = 9
    t.a = "b\{start()}"
    t.n = start() + 1
    let u = t.copy()
    let deep = nest([1, 2], start())
    let h = Held { of: Odd { n: 1 }, n: start() }.copy()
    let r = fromJson<Two<Int64>>("{\"a\":1,\"n\":2}")
    let n = match r { Valid(v) => v.n, Invalid(_) => 9 }
    let w = fromJson<Two<Int64>>("{\"a\":1,\"n\":9}")
    let m = match w { Valid(_) => 0, Invalid(e) => e.length }
    print("\{u.a} \{u.n} \{deep.a.a.length} \{h.of.n} \{n} \{m}")
    return 0
}
"#;
    let ran = audited_run("ruleholds", &format!("{head}\n{holds}"));
    assert_eq!(ran, (Some(0), "b2 3 2 2 2 1\n".to_string()));
}

// A generic type at an argument of its own is nested, not recursive: it owns heap where
// its parts do. One that owns none is a plain value, which a second name copies.
#[test]
fn a_nested_generic_record_owns_what_its_parts_do() {
    let src = r#"import { print } from "std/io"
type Two<T> = { a: T, b: T }
type Tree<T> = { v: T, kids: Array<Tree<T>> }
fn main() -> Int64 {
    let deep = Two { a: Two { a: 1, b: 2 }, b: Two { a: 3, b: 4 } }
    let one = deep
    let two = deep
    let text = Two { a: Two { a: "a\{deep.a.a}", b: "b" }, b: Two { a: "c", b: "d" } }
    let copy = text.copy()
    let tree = Tree { v: Two { a: 5, b: 6 }, kids: [Tree { v: Two { a: 7, b: 8 }, kids: [] }] }
    print("\{one.a.b} \{two.b.b} \{copy.a.a} \{text.b.b} \{tree.kids[0].v.b}")
    return 0
}
"#;
    let want = "2 4 a1 d 8\n".to_string();
    assert_eq!(audited_run("nestedgeneric", src), (Some(0), want));
}

// A union runs the release of the case it holds, once, wherever the union ends,
// and a pattern takes the value apart only by a written `consume`.
#[test]
fn a_union_releases_the_case_it_holds() {
    let src = r#"type Door = { id: Int64, s: String }

impl Owned for Door {
    fn release(consume self) { print("door \{self.id}") }
}

type Tick = {}

impl Owned for Tick {
    fn release(consume self) { print("tick") }
}

type Num = { kind: "num", id: Int64 }

impl Owned for Num {
    fn release(consume self) { print("\{self.kind} \{self.id}") }
}

type Wide = { at: (Int64, String, Int64), xs: Array<Int64> }

impl Owned for Wide {
    fn release(consume self) { print("wide \{self.at.1} \{self.xs.length}") }
}

type Wall = { w: String }
type Side = Door | Wall | Tick | Num | Wide
type Two = Door | Wall
type Nil = {}
type Cons<T> = { head: T, tail: List<T> }
type List<T> = Nil | Cons<T>

impl<T> Owned for Cons<T> {
    fn release(consume self) { print("cons") }
}

type Room = { side: Side, n: Int64 }

fn door(id: Int64) -> Door { return Door { id: id, s: "s\{id}" } }

fn side(id: Int64) -> Side { return door(id) }

fn keep(s: consume String) { print("keep \{s}") }

fn held() {
    let a: Side = Num { kind: "num", id: 1 }
    let b: Side = Tick
    let c: Side = Wide { at: (1, "t\{1}", 2), xs: [1, 2, 3] }
    let two: Two = door(2)
    let wider: Side = two
    let list: List<String> = Cons { head: "a\{1}", tail: Cons { head: "b\{2}", tail: Nil } }
    let room = Room { side: side(3), n: 1 }
    let some = Some(side(4))
    print("held")
}

fn stored() {
    let mut xs: Array<Side> = [side(5), Wall { w: "w\{1}" }]
    xs[0] = side(6)
    let mut m: Map<String, Side> = [:]
    m["k"] = side(7)
    m["k"] = side(8)
    let mut x = side(9)
    x = Tick
    print("stored")
    xs.clear()
    drop m
}

fn main() -> Int64 {
    held()
    stored()
    patterns()
    return 0
}

fn idOf(s: Side) -> Int64 {
    return match s { Door { id } => id, Num { id } => id, Wall { w } => 0, Tick => 0, Wide { at } => 0 }
}

fn patterns() {
    if let Door(id, _) = side(10) { print("read \{id}") }
    if let Door(_, s) = side(11) { keep(s) }
    match door(12) { Door(id, _) => print("read \{id}") }
    let d = door(13)
    let Door { s } = consume d
    print("took \{s}")
    let n = Num { kind: "num", id: 14 }
    let Num { id } = consume n
    print("took \{id}")
    print("id \{idOf(side(15))}")
}
"#;
    let want = [
        "held",
        "door 4",
        "door 3",
        "cons",
        "cons",
        "door 2",
        "wide t1 3",
        "tick",
        "num 1",
        "door 5",
        "door 7",
        "door 9",
        "stored",
        "door 6",
        "door 8",
        "tick",
        "read 10",
        "door 10",
        "keep s11",
        "read 12",
        "door 12",
        "took s13",
        "took 14",
        "door 15",
        "id 15",
    ];
    let out = want.map(|l| format!("{l}\n")).concat();
    assert_eq!(audited_run("unionrelease", src), (Some(0), out));
}

// The keys a map hands out, and the one a tally inserts, are copies too.
#[test]
fn a_maps_keys_are_copied_by_their_impl() {
    let src = r#"type Tag = { n: Int64, s: String }

impl Copy for Tag {
    fn copy(self) -> Tag { return Tag { n: self.n + 1, s: "\{self.s}+" } }
}

type Key = { tag: Tag }

fn main() -> Int64 {
    let mut m: Map<Key, Int64> = [:]
    m[Key { tag: Tag { n: 1, s: "a" } }] = 5
    for k in m { print("\{k.tag.n} \{k.tag.s} \{m.has(k)}") }
    let mut t: Map<Key, Int64> = [:]
    let key = Key { tag: Tag { n: 1, s: "b" } }
    t.tally(key, 1)
    print(t.has(key))
    return 0
}
import { print } from "std/io"
"#;
    assert_eq!(
        audited_run("copykeys", src),
        (Some(0), "2 a+ false\nfalse\n".to_string())
    );
}

// The check a fact would have removed runs where an `impl Copy` answers another
// value: a copy, and what a closure keeps.
#[test]
fn a_copied_part_keeps_the_checks_of_its_receiver() {
    let head = r#"import { print } from "std/io"
type S = { xs: Array<Int64> }
impl Copy for S { fn copy(self) -> S { return S { xs: [] } } }
type H = { s: S, k: String }
fn size(h: H) -> Int64 { return h.s.xs.length }
fn keep(h: consume H, i: Int64) -> fn() -> Int64 {
    if 0 <= i && i < h.s.xs.length { return () -> size(h) + h.s.xs[i] }
    return () -> 0
}
fn main() -> Int64 {
    let h = H { s: S { xs: [1, 2, 3] }, k: "k" }
"#;
    for tail in [
        "    let i = 2\n    if i < h.s.xs.length { print(h.copy().s.xs[i]) }\n    return 0\n}\n",
        "    let f = keep(h, 2)\n    print(f())\n    return 0\n}\n",
    ] {
        let (code, out) = audited_run("copychecks", &format!("{head}{tail}"));
        assert_eq!(code, Some(1), "{tail}");
        assert_eq!(out, "error: array index 2 out of bounds\n", "{tail}");
    }
}

// A `?` in a later operand leaves before the consumer of the earlier ones runs,
// so its failure exit releases what they hold: a receiver taken for a
// write-back, a key, an argument, a part of a literal, an operand in a join arm.
#[test]
fn a_try_releases_the_operands_evaluated_before_it() {
    let src = r#"type C = { b: Array<String> }
type P = { x: String, y: String }
type R = { s: String }

fn f(s: String) -> Result<String, String> {
    if s == "bad" { return Err("no".copy()) }
    return Ok(s.copy())
}

fn o(s: String) -> Option<String> {
    if s == "bad" { return None }
    return Some(s.copy())
}

fn mk() -> R { return R { s: "m".copy() } }
fn g2(a: String, b: String) -> Int64 { return a.byteLength + b.byteLength }
fn h(a: consume String, b: consume String) -> Int64 { return a.byteLength + b.byteLength }

fn field(s: String) -> Result<Int64, String> {
    let mut c = C { b: [] }
    c.b.push(f(s)?)
    return Ok(c.b.length)
}

fn key(s: String) -> Result<Int64, String> {
    let mut m: Map<String, String> = [:]
    m["k".copy()] = f(s)?
    return Ok(m.length)
}

fn operands(s: String) -> Result<Int64, String> {
    return Ok(g2("a".copy(), f(s)?) + h("a".copy(), f(s)?) + g2(mk().s, f(s)?))
}

fn parts(s: String) -> Result<Int64, String> {
    let xs = ["a".copy(), f(s)?]
    let p = P { x: "a".copy(), y: "b".copy() + f(s)? }
    return Ok(xs.length + p.y.byteLength)
}

fn arms(s: String) -> Result<Int64, String> {
    let n = g2("a".copy(), if s == "q" { "x".copy() } else { f(s)? })
    return Ok(n + g2("a".copy(), match o(s) { Some(v) => "x".copy() + v, None => f(s)? }))
}

fn option(s: String) -> Option<Int64> {
    let mut c = C { b: [] }
    c.b.push(o(s)?)
    return Some(g2("a".copy(), o(s)?))
}

fn show(r: Result<Int64, String>) {
    match r {
        Ok(n) => print(n),
        Err(e) => print(e),
    }
}

fn main() -> Int64 {
    for s in ["a", "bad"] {
        show(field(s))
        show(key(s))
        show(operands(s))
        show(parts(s))
        show(arms(s))
        print(option(s) ?? 0)
    }
    return 0
}
import { print } from "std/io"
"#;
    assert_eq!(
        audited_run("tryheld", src),
        (
            Some(0),
            "1\n1\n6\n4\n5\n2\nno\nno\nno\nno\nno\n0\n".to_string()
        )
    );
}

/// The field-move family: a record moved out of a field of a local, by
/// `let g = consume r.g` or into a `consume` parameter, left early by
/// `return`, `break` or `?`, then taken apart one or two fields at a time.
/// Each shape runs once through and once out at the exit. A take out of
/// `let g = r.g`, an alias, is refused (refusals.rs, r98).
#[test]
fn a_record_moved_out_of_a_field_is_taken_apart_and_released_once() {
    // A field's type, a value, the value's measure, and that measure.
    let kinds = r#"String|"ab".copy()|v.byteLength|2
Bx|Bx { s: "abc".copy() }|v.s.byteLength|3
Array<String>|["a".copy(), "bc".copy()]|v.length|2
K|Ka("abcd".copy())|match consume v { Ka(s) => s.byteLength, Kb => 0 }|4
Option<String>|Some("abcde".copy())|match consume v { Some(s) => s.byteLength, None => 0 }|5"#;
    // An exit, what it adds through, and what a run out at it gives by `let`
    // and by passing. A `consume` parameter taken apart in a loop is
    // refused, its hole on one edge of the join, so no passing shape breaks.
    let exits = [
        ("if g.z.byteLength == k { return 99 }", "0", 99, Some(102)),
        ("if g.z.byteLength == k { break }", "0", 0, None),
        ("let w = gate(g.z.byteLength, k)?", "w", 99, Some(99)),
    ];
    let mut src = String::from(
        "type Bx = { s: String }\ntype Ka = { value: String } type Kb = {} type K = Ka | Kb\n\
         fn gate(z: Int64, k: Int64) -> Option<Int64> {\nif z == k { return None }\nreturn Some(z)\n}\n",
    );
    let (mut main, mut want, mut i) = (String::new(), String::new(), 0);
    for kind in kinds.lines() {
        let k: Vec<&str> = kind.split('|').collect();
        let (ty, mk, eat, m) = (k[0], k[1], k[2], k[3].parse::<i64>().unwrap());
        for (leave, w, by_let, by_pass) in exits {
            let opt = w == "w";
            let (q, rt, some) = match opt {
                true => ("?", "Option<Int64>", "Some"),
                false => ("", "Int64", ""),
            };
            let (open, close) = match by_pass {
                None => ("while true {\n", "}\nreturn 0\n"),
                Some(_) => ("", ""),
            };
            for (pass, out) in [(false, Some(by_let)), (true, by_pass)] {
                let Some(out) = out else { continue };
                for parts in [1, 2] {
                    let b = match parts {
                        2 => format!("eat{i}(consume g.y)"),
                        _ => "0".to_string(),
                    };
                    let take = format!("{leave}\nlet a = eat{i}(consume g.x)\nlet b = {b}\n");
                    src += &format!(
                        "type In{i} = {{ x: {ty}, y: {ty}, z: String }}\ntype Ou{i} = {{ g: In{i}, c: String }}\n\
                         fn mk{i}() -> Ou{i} {{\nlet g = In{i} {{ x: {mk}, y: {mk}, z: \"zz\".copy() }}\n\
                         return Ou{i} {{ g: g, c: \"ccc\".copy() }}\n}}\n\
                         fn eat{i}(v: consume {ty}) -> Int64 {{ return {eat} }}\n"
                    );
                    src += &match pass {
                        true => format!(
                            "fn use{i}(g: consume In{i}, k: Int64) -> {rt} {{\n{take}\
                             return {some}(a + b + g.z.byteLength + {w})\n}}\n\
                             fn in{i}(k: Int64) -> {rt} {{\nlet r = mk{i}()\nlet n = use{i}(consume r.g, k){q}\n\
                             let c = consume r.c\nreturn {some}(n + c.byteLength)\n}}\n"
                        ),
                        false => format!(
                            "fn in{i}(k: Int64) -> {rt} {{\n{open}let r = mk{i}()\nlet g = consume r.g\n{take}\
                             let c = consume r.c\nreturn {some}(a + b + c.byteLength + g.z.byteLength + {w})\n{close}}}\n"
                        ),
                    };
                    let run = match opt {
                        true => format!("match in{i}(k) {{ Some(v) => v, None => 99 }}"),
                        false => format!("in{i}(k)"),
                    };
                    src += &format!("fn run{i}(k: Int64) -> Int64 {{ return {run} }}\n");
                    main += &format!("print(\"\\{{run{i}(0)}} \\{{run{i}(2)}}\")\n");
                    want += &format!("{} {out}\n", m * parts + 5 + 2 * opt as i64);
                    i += 1;
                }
            }
        }
    }
    src += &format!("fn main() -> Int64 {{\n{main}return 0\n}}\n");
    assert_eq!(audited_run("fieldmove", &src), (Some(0), want));
}

/// `T?(v)` consumes `v`, so where the rule fails the value ends there: `None` holds nothing.
#[test]
fn a_refused_construction_releases_its_operand() {
    clean_on_both_routes(
        &common::scratch("refused-construction"),
        "refused",
        "type Short = String where value.byteLength < 4\n\
         fn main() -> Int64 {\n\
         for t in [\"ABCDE\", \"AB\"] {\n\
         print(Short?(t.toAsciiLower()) ?? \"none\")\n\
         }\n\
         print(Short?(\"a literal\") ?? \"none\")\n\
         return 0\n\
         }\n",
        "none\nab\nnone",
    );
}

/// `clear`, `append` and `copyFrom` work for every element type: each releases what it drops and
/// copies what it copies, so an `Array<String>` and an array of records owning heap run clean
/// under the free audit on the engine (`vyrn run`) and on the wasm2c route (`vyrn build`).
#[test]
fn array_clear_append_and_copy_from_release_and_copy_their_elements() {
    let dir = common::scratch("array-elements");
    let rec = "type Row = { name: String, tags: Array<String> } \
               fn row(n: consume String) -> Row { let mut t: Array<String> = [] t.push(n + \"!\") \
               return Row { name: n, tags: t } }";
    let cases = [
        (
            "strings",
            "fn main() -> Int64 { let mut a: Array<String> = [\"a\".copy(), \"b\".copy()] \
             let mut b: Array<String> = [\"c\".copy()] a.append(consume b) \
             let c: Array<String> = [\"d\".copy(), \"e\".copy(), \"f\".copy()] \
             a.append(c.copy()) print(a.length) let mut d: Array<String> = [\"x\".copy()] \
             d.copyFrom(a) print(d[4]) a.clear() print(a.length) a.push(\"g\".copy()) \
             print(a[0] + c[2] + d[0]) return 0 }\nimport { print } from \"std/io\"\n"
                .to_string(),
            "6\ne\n0\ngfa",
        ),
        (
            "records",
            format!(
                "{rec} fn main() -> Int64 {{ let mut a: Array<Row> = [] a.push(row(\"a\".copy())) \
                 let mut b: Array<Row> = [] b.push(row(\"b\".copy())) a.append(b) \
                 let mut d: Array<Row> = [] d.push(row(\"z\".copy())) d.copyFrom(a) \
                 a.clear() print(a.length) print(d[1].name + d[1].tags[0]) \
                 d.copyFrom(d) print(d.length) return 0 }}"
            ),
            "0\nbb!\n2",
        ),
    ];
    for (name, src, prints) in cases {
        clean_on_both_routes(&dir, name, &src, prints);
    }
}

/// A value that only some branches move is released in the others and in no branch that
/// moved it, whatever the branches are part of: a returned `if` or `match`, one inside
/// the other, a binding, an assignment, a `?`, and a turn of a loop. The rows of a
/// returned `if` had one key, so each branch ran the releases the other owed.
const MOVED_IN_SOME_BRANCHES: &str = r#"type R = { a: String, b: String, c: String }
type One = { value: String } type Two = { first: String, second: String } type Zero = {} type E = One | Two | Zero
fn e(c: Int64, x: String) -> E {
    let s = x + "!"
    let t = x + "?"
    return if c == 0 { One(s) } else if c == 1 { Two(s, t) } else { Zero }
}
fn tmp(c: Bool, x: String) -> Array<String> {
    return if c { [x + "1", x + "2"] } else { [] }
}
fn part(c: Int64, x: String) -> String {
    let r = R { a: x + "a", b: x + "b", c: x + "c" }
    let k = consume r.c
    return if c == 0 { consume r.a } else if c == 1 { consume r.b } else { k }
}
fn loopRet(c: Bool, xs: Array<String>) -> Option<String> {
    let mut last = ""
    for x in xs {
        let y = x + "!"
        if x == "stop" {
            return if c { Some(last) } else { Some(y) }
        }
        last = y
    }
    return if c { None } else { Some(last) }
}
fn binder(o: consume Option<String>, c: Bool) -> String {
    return match consume o {
        Some(s) => if c { s } else { "no" },
        None => "none",
    }
}
fn cond(xs: consume Array<String>) -> Array<String> {
    return if xs.length > 1 { xs } else { ["few"] }
}
fn propagate(c: Bool, x: String) -> Result<String, String> {
    let s = x + "!"
    let n = parse(c)?
    return if n > 0 { Ok(s) } else { Err(s + "e") }
}
fn parse(c: Bool) -> Result<Int64, String> { return if c { Ok(1) } else { Err("bad" + "x") } }
fn unwrapped(c: Bool, x: String) -> String {
    let s = x + "!"
    let v = if c { s } else { "l" + x }
    let w = match Some(c) { Some(k) => v, None => "q" + x }
    return w
}
fn whole(c: Bool, x: String) -> String {
    let mut s = x + "!"
    let mut acc = ""
    if c { acc = s } else { acc = "n" + x }
    s = x + "again"
    return acc + s
}
fn param(c: Bool, x: consume String) -> Option<String> {
    return if c { Some(x) } else { None }
}
fn ifMatch(d: Bool, c: Option<Int64>, x: String) -> String {
    let s = x + "!"
    return if d { match c { Some(n) => s, None => "" } } else { "f" }
}
fn holesMatch(c: Option<Int64>, x: String) -> R {
    let r = R { a: x + "!", b: x + "?", c: x + "." }
    let t = consume r.a
    return match c { Some(n) => R { a: t, b: consume r.b, c: "" }, None => R { a: "", b: "", c: "" } }
}
fn show(e: E) -> String { return match e { One(a) => a.copy(), Two(a, b) => a + b, Zero => "zero" } }
fn main() -> Int64 {
    let mut i = 0
    while i < 3 {
        print(show(e(i, "word word word")))
        print(part(i, "part part part"))
        i = i + 1
    }
    for c in [true, false] {
        print(tmp(c, "tmp tmp tmp").length.toString())
        print(loopRet(c, ["one", "two", "stop"]) ?? "none")
        print(loopRet(c, ["one", "two"]) ?? "none")
        print(binder(Some("bind " + "bind"), c))
        print(cond(if c { ["a" + "b", "c" + "d"] } else { ["a" + "b"] })[0])
        print(match propagate(c, "prop prop") { Ok(v) => v, Err(m) => "err " + m })
        print(unwrapped(c, "unwrap unwrap"))
        print(whole(c, "whole whole"))
        print(param(c, "param " + "param") ?? "none")
        let n: Option<Int64> = if c { Some(1) } else { None }
        print(ifMatch(true, n, "if match") + ifMatch(false, n, "if match"))
        let h = holesMatch(n, "holes holes")
        print(h.a + h.b)
    }
    return 0
}
"#;

#[test]
fn a_value_moved_in_some_branches_is_released_in_the_others() {
    let dir = std::env::temp_dir().join(format!("vyrn-branchmove-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let prints = "\
word word word!\n\
part part parta\n\
word word word!word word word?\n\
part part partb\n\
zero\n\
part part partc\n\
2\n\
two!\n\
none\n\
bind bind\n\
ab\n\
prop prop!\n\
unwrap unwrap!\n\
whole whole!whole wholeagain\n\
param param\n\
if match!f\n\
holes holes!holes holes?\n\
0\n\
stop!\n\
two!\n\
no\n\
few\n\
err badx\n\
lunwrap unwrap\n\
nwhole wholewhole wholeagain\n\
none\n\
f";
    clean_on_both_routes(&dir, "branches", MOVED_IN_SOME_BRANCHES, prints);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Runs `src` as `name` under the free audit on the engine (`vyrn run`) and on the wasm2c route
/// (`vyrn build`), and asserts that each exits 0 and prints `prints`.
fn clean_on_both_routes(dir: &Path, name: &str, src: &str, prints: &str) {
    let file = dir.join(format!("{name}.vyrn"));
    std::fs::write(&file, common::with_imports(&src)).unwrap();
    let run = Command::new(env!("CARGO_BIN_EXE_vyrn"))
        .env("VYRN_LEAK_CHECK", "1")
        .arg("run")
        .arg(&file)
        .output()
        .expect("vyrn run");
    let out = String::from_utf8_lossy(&run.stdout).replace("\r\n", "\n");
    assert_eq!(
        (run.status.code(), out.trim_end()),
        (Some(0), prints),
        "{name} on the engine: {}",
        String::from_utf8_lossy(&run.stderr)
    );
    let exe = dir.join(format!("{name}.exe"));
    let build = Command::new(env!("CARGO_BIN_EXE_vyrn"))
        .env("VYRN_LEAK_CHECK", "1")
        .arg("build")
        .arg(&file)
        .arg("-o")
        .arg(&exe)
        .output()
        .expect("vyrn build");
    assert_eq!(
        build.status.code(),
        Some(0),
        "{name}: {}",
        String::from_utf8_lossy(&build.stderr)
    );
    let native = Command::new(&exe).output().expect("the native program");
    let out = String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n");
    assert_eq!(
        (native.status.code(), out.trim_end()),
        (Some(0), prints),
        "{name} on the wasm2c route: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

/// Arguments with names run as they are written and reach their parameters: owned ones,
/// `modify` ones, a lambda with a capture, a default between them, through a function, a
/// type's own function, a protocol's member and a bound.
#[test]
fn arguments_with_names_run_as_written_and_reach_their_parameters() {
    let src = r#"
protocol Grows {
    fn grown(self, by: Int64, most: Int64) -> Int64
}

type Box = { w: Int64 }

impl Grows for Box {
    fn grown(self, by: Int64, most: Int64) -> Int64 {
        return if self.w + by > most { most } else { self.w + by }
    }
}

impl Box {
    fn of(w: Int64, h: Int64) -> Box {
        return Box { w: w * 10 + h }
    }

    fn put(modify self, at: Int64, to: Int64 = -9, twice: Bool = false) {
        self.w = at * 100 + to * (if twice { 2 } else { 1 })
    }
}

fn say(text: String) -> String {
    print("runs \{text}")
    return text + "."
}

fn join(left: consume String, mid: fn(String) -> String, right: String) -> String {
    return left + mid("-") + right
}

fn note(into: modify Array<String>, what: consume String) {
    into.push(what)
}

fn bound<T: Grows>(s: T) -> Int64 {
    return s.grown(most: 5, by: 3)
}

fn main() -> Int64 {
    let name = say("name")
    print(join(right: say("right"), mid: s -> s + name, left: say("left")))
    let mut log = [name.copy()]
    note(what: say("what"), into: log)
    note(log, what: name)
    print("\{log}")
    let mut b = Box.of(h: 4, w: 3)
    print("\{b.grown(most: 50, by: 1)} \{bound(b)} \{b::Grows.grown(most: 1, by: 1)}")
    b.put(2, twice: true)
    print("\{b.w}")
    print("\{[1, 2].fold(f: (a, x) -> a + x, init: 4)}")
    return 0
}
"#;
    let prints = "runs name\nruns right\nruns left\nleft.-name.right.\nruns what\n[name., what., name.]\n35 5 1\n182\n7";
    clean_on_both_routes(&common::scratch("argument-names"), "names", src, prints);
}

/// An array of a generic type with a declared release, `Array<Slots<String>>`, releases each
/// element through that release at the element's type, which the lowering instantiates from
/// the array's deep release.
#[test]
fn an_array_of_a_generic_owned_type_releases_each_element() {
    let src = "import { Slots } from \"std/collections/slots\"                fn main() -> Int64 { let mut s: Slots<String> = Slots.new()                let h = s.insert(\"a\" + \"b\") let mut xs: Array<Slots<String>> = []                xs.push(s) print(xs.length) return 0 }\nimport { print } from \"std/io\"\n";
    clean_on_both_routes(&common::scratch("slots-array"), "slots", src, "1");
}

/// `drop` releases any value the compiler releases, as its scope's end would:
/// a `Json`, whose release the compiler writes, and a record that declares
/// none. A leak exits 135 and a double free 134 under the audit, on the
/// engine and, where clang, wabt and simde are found, on the wasm2c route.
#[test]
fn drop_releases_a_value_whose_release_the_compiler_writes() {
    let src = "import { Json, emit, JsonNumber, JNum, JStr, JArr } from \"std/json\"\n\
               type Pair = { name: String, tags: Array<String> }\n\
               fn main() -> Int64 {\n\
               let v: Json = JArr([JStr(\"a\" + \"b\"), JNum(JsonNumber.parse(\"1e\" + \"2\") ?? JsonNumber.of(1))])\n\
               print(emit(v.copy()))\n\
               drop v\n\
               let p = Pair { name: \"n\" + \"m\", tags: [\"x\" + \"y\"] }\n\
               print(p.name)\n\
               drop p\n\
               return 0\n\
               }\nimport { print } from \"std/io\"\n";
    let want = (Some(0), "[\"ab\",1e2]\nnm\n".to_string());
    assert_eq!(audited_run("dropowned", src), want);
    let root = repo("");
    let wasm2c = vyrn_codegen::toolchain::wasm2c_from(&root).ok().flatten();
    let (Some(w), Some((simde, _)), Some(_)) = (
        wasm2c,
        vyrn_codegen::toolchain::simde_from(&root),
        vyrn_codegen::toolchain::find_clang(),
    ) else {
        eprintln!("SKIP the route's leg: clang, wabt or simde is missing");
        return;
    };
    let dir = common::scratch("dropowned");
    let (file, exe) = (dir.join("m.vyrn"), dir.join("m.exe"));
    std::fs::write(&file, common::with_imports(src)).unwrap();
    let build = common::vyrn()
        .env("VYRN_LEAK_CHECK", "1")
        .env("VYRN_WASM2C", &w.exe)
        .env("VYRN_SIMDE", &simde)
        .arg("build")
        .arg(&file)
        .arg("-o")
        .arg(&exe)
        .output()
        .expect("vyrn build");
    assert!(build.status.success(), "{}", common::norm(&build.stderr));
    let o = Command::new(&exe).output().expect("run the build");
    assert_eq!((o.status.code(), common::norm(&o.stdout)), want);
}

/// A generic body pushes into `BoundedArray<T, N>` at the capacity its
/// caller fixes, and every pushed `String` is released once.
#[test]
fn a_generic_body_pushes_into_a_bounded_array_of_its_capacity() {
    let src = r#"fn pair<T, N: UInt32>(a: consume T, b: consume T) -> BoundedArray<T, N> {
    let mut ys: BoundedArray<T, N> = []
    ys.push(a)
    ys.push(b)
    return ys
}
fn main() -> Int64 {
    let xs: BoundedArray<String, 4> = pair("a", "bc")
    let ns: BoundedArray<Int64, 2> = pair(5, 7)
    print(xs[1])
    let n = xs.length + ns.length + ns[0] + ns[1]
    drop xs
    return n
}
import { print } from "std/io"
"#;
    assert_eq!(audited_run("genpush", src), (Some(16), "bc\n".to_string()));
}

/// A push past the capacity of a `BoundedArray` traps, and `SmallArray` moves
/// its elements to the heap there. Each is released once on both sides.
#[test]
fn a_full_bounded_array_traps_and_a_small_array_moves_to_the_heap() {
    let src = r#"import { SmallArray } from "std/collections/small-array"
import { print } from "std/io"
fn filled<N: UInt32>(n: Int64) -> SmallArray<String, N> {
    let mut xs: SmallArray<String, N> = []
    for i in 0..n { xs.push("s\{i}") }
    return xs
}
fn joined<N: UInt32>(xs: SmallArray<String, N>) -> String {
    let mut out = ""
    for i in 0..xs.length { out += xs[i] }
    return out
}
fn main() -> Int64 {
    let near = filled<3>(3)
    let mut far = filled<3>(5)
    far[4] = far[0].copy()
    print("\{joined(near)} \{joined(far)}")
    return near.length + far.length
}
"#;
    let want = (Some(8), "s0s1s2 s0s1s2s3s0\n".to_string());
    assert_eq!(audited_run("smallfar", src), want);
    let full = "fn main() -> Int64 {
    let mut xs: BoundedArray<Int64, 2> = [1, 2]
    xs.push(3)
    return xs.length
}
";
    let refused = (
        Some(1),
        "error: push: the BoundedArray is full\n".to_string(),
    );
    assert_eq!(audited_run("full", full), refused);
    let many = r#"import { bounded } from "std/arrays/fixed"
fn held<N: UInt32>(xs: consume Array<String, 3>) -> BoundedArray<String, N> { return bounded(xs) }
fn main() -> Int64 {
    let xs = held<4>(["a\{1}", "b", "c"])
    if xs[0] != "a1" || xs.length != 3 { return 9 }
    let ys = held<2>(["a", "b", "c"])
    return ys.length
}
"#;
    assert_eq!(audited_run("many", many), refused);
}

/// A push into a full array reads its element out of the block the growth leaves, and a
/// container that moves to the heap moves each element once, with no room in the value too.
#[test]
fn a_push_that_grows_keeps_every_element() {
    let src = r#"import { print } from "std/io"
import { SmallArray } from "std/collections/small-array"
type P = { s: String, n: Int64, m: Int64 }
type Q = { a: Int64, b: Int64, c: Int64 }
type Held = { qs: Array<Q>, names: Array<String> }
fn grow<N: UInt32>(count: Int64) -> SmallArray<P, N> {
    let mut xs: SmallArray<P, N> = []
    for i in 0..count { xs.push(P { s: "s\{i}", n: i, m: -i }) }
    return xs
}
fn total<N: UInt32>(count: Int64) -> String {
    let xs = grow<N>(count)
    let mut out = ""
    for x in xs { out += "\{x.s}\{x.n + x.m}" }
    return out + " \{grow<N>(count).intoArray().length}"
}
fn main() -> Int64 {
    let mut h = Held { qs: [Q { a: 1, b: 2, c: 3 }], names: ["n\{0}"] }
    for i in 0..20 {
        h.qs.push(h.qs[i])
        h.names.push(h.names[i].copy())
        h.names.push("n\{i}")
    }
    let last = h.qs[h.qs.length - 1]
    print("\{h.qs.length} \{last.a}\{last.b}\{last.c} \{h.names.length} \{h.names[39]}")
    print(total<0>(0))
    print(total<0>(3))
    print(total<2>(2))
    print(total<2>(7))
    return 0
}
"#;
    let out = "21 123 41 n1\n 0\ns00s10s20 3\ns00s10 2\ns00s10s20s30s40s50s60 7\n";
    assert_eq!(audited_run("grows", src), (Some(0), out.to_string()));
}

/// A result built in the caller's storage from its `let` on never meets the storage of
/// what it is built from: the name it replaces, module state, an element, a `modify`
/// argument, and itself by recursion.
#[test]
fn a_result_built_in_the_callers_storage_reads_the_old_value_whole() {
    let src = r#"import { print } from "std/io"
type P = { a: String, b: String, n: Int64, m: Int64 }
let mut state = P { a: "a\{1}", b: "b\{1}", n: 1, m: 2 }
fn turned(p: P) -> P {
    let mut out = P { a: "", b: "", n: 0, m: 0 }
    out.a = p.b.copy()
    out.b = p.a.copy()
    out.n = p.m
    out.m = p.n
    return out
}
fn fromState() -> P {
    let mut out = P { a: "", b: "", n: 0, m: 0 }
    out.n = state.m
    out.m = state.n
    out.a = state.b.copy()
    out.b = state.a.copy()
    return out
}
fn taking(p: modify P) -> P {
    let mut out = P { a: "x\{p.n}", b: "", n: p.n, m: 9 }
    p.n = 7
    out.b = p.a.copy()
    out.m = p.n
    return out
}
fn deep(n: Int64) -> P {
    let mut out = P { a: "d\{n}", b: "", n: n, m: 0 }
    if n > 0 {
        let under = deep(n - 1)
        out.b = "\{under.a}\{under.b}"
        out.m = under.n + under.m
    }
    return out
}
fn early(n: Int64) -> P {
    let mut out = P { a: "e\{n}", b: "", n: n, m: 0 }
    for i in 0..n {
        out.m += i
        if i == 3 { return out }
    }
    out.b = "end"
    return out
}
fn text(p: P) -> String { return "\{p.a} \{p.b} \{p.n} \{p.m}" }
fn main() -> Int64 {
    let mut p = P { a: "p\{1}", b: "q\{1}", n: 3, m: 4 }
    p = turned(p)
    print(text(p))
    state = fromState()
    state = turned(state)
    state = fromState()
    print(text(state))
    let mut xs = [P { a: "r\{1}", b: "s\{1}", n: 5, m: 6 }]
    xs[0] = turned(xs[0])
    print(text(xs[0]))
    let t = taking(p)
    print("\{text(t)} | \{text(p)}")
    p = taking(p)
    print(text(p))
    print("\{text(deep(2))} \{text(early(2))} \{text(early(9))}")
    return 0
}
"#;
    let want = "q1 p1 4 3\nb1 a1 2 1\ns1 r1 6 5\nx4 q1 4 7 | q1 p1 7 3\nx7 q1 7 7\n\
                d2 d1d0 2 1 e2 end 2 1 e9  9 6\n";
    assert_eq!(audited_run("home", src), (Some(0), want.to_string()));
}

/// A loop asks once which of two arrays holds the elements only where nothing in it can
/// change the answer. A push in the loop moves the elements, a store moves none, and an
/// inner loop and a `break` see the same pick.
#[test]
fn a_loop_picks_an_array_again_after_a_write_to_either() {
    let src = r#"import { SmallArray } from "std/collections/small-array"
import { print } from "std/io"
type Held = { xs: SmallArray<String, 2>, n: Int64 }
fn grows(n: Int64) -> String {
    let mut xs: SmallArray<String, 2> = ["a\{n}"]
    let mut out = ""
    let mut i = 0
    while i < xs.length {
        out += xs[i]
        if i < n { xs.push("p\{i}") }
        i += 1
    }
    return out
}
fn shrinks(xs: modify SmallArray<String, 2>) -> String {
    let mut out = ""
    while xs.length > 0 {
        out += xs[0]
        let last = xs.pop()
    }
    return out
}
fn stores(xs: modify SmallArray<String, 2>) {
    for r in 0..2 {
        let mut i = 0
        while i < xs.length {
            xs[i] = "\{xs[i]}\{r}"
            i += 1
        }
    }
}
fn nested(a: SmallArray<String, 2>, b: SmallArray<String, 2>) -> Int64 {
    let mut n = 0
    for x in a {
        for i in 0..b.length {
            if b[i] == x { n += 1 }
            if n == 9 { break }
        }
    }
    return n
}
fn swapped(h: modify Held) -> String {
    let mut out = ""
    for i in 0..3 {
        out += h.xs[0]
        if i == 1 { h.xs = ["w", "x", "y\{h.n}"] }
        h.n += h.xs.length
    }
    return out
}
fn main() -> Int64 {
    print("\{grows(0)} \{grows(1)} \{grows(4)}")
    let mut a: SmallArray<String, 2> = ["a\{1}", "b"]
    let mut b: SmallArray<String, 2> = ["a\{1}", "b", "c", "b"]
    print("\{nested(a, b)} \{nested(b, a)} \{nested(b, b)}")
    stores(a)
    stores(b)
    print("\{a} \{b}")
    print("\{shrinks(a)} \{shrinks(b)} \{a.length}")
    let mut h = Held { xs: ["v\{1}"], n: 0 }
    print("\{swapped(h)} \{h.n} \{h.xs}")
    return 0
}
"#;
    let want = "a0 a1p0 a4p0p1p2p3\n3 3 6\n[a101, b01] [a101, b01, c01, b01]\n\
                a101a101 a101a101a101a101 0\nv1v1w 7 [w, x, y1]\n";
    assert_eq!(audited_run("repick", src), (Some(0), want.to_string()));
}

/// `t = t + a` over a type with `impl Add` builds a new value from reads of
/// `t`, so the store releases the old one, whichever side `t` is on.
#[test]
fn a_store_of_an_operators_answer_releases_the_operand_it_replaces() {
    let src = r#"type V = { data: Array<Int64> }
impl Add for V {
    fn add(self, other: V) -> V {
        return V([self.data[0] + other.data[0]])
    }
}
fn main() -> Int64 {
    let a = V([1])
    let mut t = V([2])
    for i in 0..3 {
        t = t + a
    }
    t = a + t + a
    t = t + t
    return t.data[0]
}
"#;
    assert_eq!(audited_run("opstore", src), (Some(14), String::new()));
}

/// An operator's in-place member writes into a temporary and into the target of
/// `t = t + a`, a `modify` parameter included, and never into an operand the
/// body names or a target the right side reads. Each value is released once.
#[test]
fn an_operator_writes_in_place_where_nothing_reads_its_operand_again() {
    let src = r#"import { print } from "std/io"
type V = { data: Array<Int64> }
impl Add for V {
    fn add(self, other: V) -> V {
        print("new")
        return V([self.data[0] + other.data[0]])
    }
}
impl AddAssign for V {
    fn addAssign(modify self, other: V) {
        print("in place")
        self.data[0] = self.data[0] + other.data[0]
    }
}
fn into(t: modify V, a: V) {
    t = t + a
}
fn found(ok: Bool) -> Option<V> {
    return if ok { Some(V([5])) } else { None }
}
fn both(ok: Bool, a: V) -> Option<V> {
    return Some(a + a + found(ok)?)
}
fn main() -> Int64 {
    let a = V([1])
    let mut t = V([2])
    t = t + a
    into(t, a)
    print("\{t.data[0]}")
    t = t + t
    t = a + t
    print("\{t.data[0]}")
    let n = match both(true, a) { Some(v) => v.data[0], None => 0 }
    let m = match both(false, a) { Some(_) => 1, None => 0 }
    print("\{(a + a).data[0]} \{n} \{m} \{a.data[0]}")
    return 0
}
"#;
    let want = "in place\nin place\n4\nnew\nnew\n9\nnew\nin place\nnew\nnew\n2 7 0 1\n";
    assert_eq!(audited_run("opinplace", src), (Some(0), want.to_string()));
}

/// `t = t + r` calls `add` where `r` reads out of `t`, through one local or
/// two, so an `AddAssign` refuses no program `Add` alone accepts. A
/// local that reads out of another value still lets the store write in place.
#[test]
fn an_operator_does_not_write_into_what_its_operand_reads() {
    let src = r#"import { print } from "std/io"
type V = { data: Array<Int64> }
impl Add for V {
    type Other = Array<Int64>
    fn add(self, other: Array<Int64>) -> V {
        print("new")
        let mut data = self.data.copy()
        for x in other { data.push(x) }
        return V(data)
    }
}
impl AddAssign for V {
    type Other = Array<Int64>
    fn addAssign(modify self, other: Array<Int64>) {
        print("in place")
        for x in other { self.data.push(x) }
    }
}
fn into(t: modify V, a: Array<Int64>) {
    let r = t.data
    t = t + r
    t = t + a
}
fn sum(v: V) -> Int64 {
    let mut n = 0
    for x in v.data { n = n * 3 + x }
    return n
}
fn main() -> Int64 {
    let other = V([1])
    let mut t = V([1, 2])
    let r = t.data
    t = t + r
    print("\{sum(t)}")
    let first = t.data
    let second = first
    t = t + second
    print("\{t.data.length} \{sum(t)}")
    let far = other.data
    t = t + far
    print("\{t.data.length}")
    let mut u = V([1, 2])
    into(u, far)
    print("\{u.data.length}")
    return 0
}
"#;
    let want = "new\n50\nnew\n8 4100\nin place\n9\nnew\nin place\n5\n";
    assert_eq!(audited_run("opview", src), (Some(0), want.to_string()));
}

/// What each program of [`PAYLOADS`] starts with: unions of its own that hold a function
/// value, and the functions the shapes share.
const PAYLOAD_HEAD: &str = r#"import { print } from "std/io"
type Run = { f: fn(Int64) -> Int64 }
type Both = { n: Int64, f: fn(Int64) -> Int64, g: fn(Int64) -> Int64, s: String }
type Quiet = { why: String }
type Act = Run | Both | Quiet
type Slot = { w: Option<fn(Int64) -> Int64>, k: Int64 }
type Late = { v: lazy String, n: Int64 }
type Idle = {}
type Page = Late | Idle

let mut held: Option<fn(Int64) -> Int64> = None

fn adds(s: String) -> fn(Int64) -> Int64 { return x -> x + s.byteLength }
fn ran(w: Option<fn(Int64) -> Int64>) -> Int64 { return match w { Some(f) => f(1), None => 0 } }
fn act(a: Act) -> Int64 {
    return match a { Run(f) => f(1), Both(n, f, g, s) => f(n) + g(n), Quiet(q) => q.byteLength }
}
fn made(s: String, ok: Bool) -> Result<fn(Int64) -> Int64, String> {
    if ok { return Ok(adds(s)) }
    return Err("no \{s}")
}
fn tried(s: String) -> Result<Int64, String> {
    let f = made(s, true)?
    return Ok(f(2))
}
"#;

/// A shape that holds a two-word payload, what its program adds to [`PAYLOAD_HEAD`], the body of
/// its `main` and what it prints.
const PAYLOADS: &[(&str, &str, &str, &str)] = &[
    (
        "a local",
        "",
        r#"let w: Option<fn(Int64) -> Int64> = Some(x -> x + t.byteLength)"#,
        "",
    ),
    (
        "a store in a loop",
        "",
        r#"let mut w: Option<fn(Int64) -> Int64> = None
    for i in 0..1000 { let s = "\{i}"  w = Some(x -> x + s.byteLength) }
    print(ran(w))"#,
        "4\n",
    ),
    (
        "module state",
        "",
        r#"for i in 0..12 { let s = "\{i}"  held = Some(x -> x + s.byteLength) }
    print(ran(held))
    held = None"#,
        "3\n",
    ),
    (
        "a field",
        "",
        r#"let mut r = Slot { w: Some(adds(t)), k: 1 }
    r.w = Some(adds("\{123}"))
    let c = r.copy()
    print(ran(r.w) + ran(c.w))"#,
        "8\n",
    ),
    (
        "an array",
        "",
        r#"let mut xs: Array<Option<fn(Int64) -> Int64>> = [None]
    xs.push(Some(adds(t)))
    xs[0] = Some(adds("\{12}"))
    xs[0] = Some(adds("\{123}"))
    print(ran(xs[0]) + ran(xs[1]))
    let last = xs.pop()"#,
        "14\n",
    ),
    (
        "a map",
        "",
        r#"let mut m: Map<String, Option<fn(Int64) -> Int64>> = [:]
    m["k"] = Some(adds(t))
    m["k"] = Some(adds("\{123}"))
    print(m.length)"#,
        "1\n",
    ),
    (
        "a copy",
        "",
        r#"let w = Some(adds(t))
    let c = w.copy()
    print(ran(w) + ran(c))"#,
        "20\n",
    ),
    (
        "an `Option` in an `Option`",
        "",
        r#"let w = Some(Some(adds(t)))
    let c = w.copy()
    print(match c { Some(i) => ran(i), None => 0 })"#,
        "10\n",
    ),
    (
        "a `Result`",
        "",
        r#"let a = made(t, true)
    let b = made(t, false)
    print(match b { Ok(f) => 0, Err(m) => m.byteLength })
    print(match tried(t) { Ok(n) => n, Err(m) => 0 })"#,
        "12\n11\n",
    ),
    (
        "a union of the program's own",
        "",
        r#"let a: Act = Run { f: adds(t) }
    let mut b: Act = Both { n: 1, f: adds(t), g: adds(t), s: "\{5}" }
    let c = b.copy()
    b = Quiet { why: "\{1234}" }
    print(act(a) + act(b) + act(c))"#,
        "34\n",
    ),
    (
        "a `lazy` field",
        "",
        r#"let p: Page = Late { v: () -> "\{t}x", n: 1 }"#,
        "",
    ),
    (
        "a body that waits",
        r#"import { Duration } from "std/time/duration"
import { sleep } from "std/task"
fn waited(f: consume fn(Int64) -> Int64) -> Int64 {
    let h: Option<fn(Int64) -> Int64> = Some(f)
    await sleep(Duration.millis(1))
    let c = h.copy()
    await sleep(Duration.millis(1))
    return ran(h) + ran(c)
}
"#,
        r#"print(await waited(adds(t)))"#,
        "20\n",
    ),
    (
        "a result of another thread",
        r#"import { parallelMap } from "std/parallel"
"#,
        r#"let mut ns: Array<Int64> = []
    for i in 0..5000 { ns.push(i) }
    let mut sum = 0
    for w in parallelMap(ns, n -> Some(adds("\{n}"))) { sum += ran(w) }
    print(sum)"#,
        "23890\n",
    ),
    (
        "a record of two numbers with a `release`",
        r#"type Door = { a: Int64, b: Int64 }

impl Owned for Door {
    fn release(consume self) { print("shut \{self.a}") }
}
"#,
        r#"let mut d: Option<Door> = Some(Door { a: 1, b: 0 })
    d = None
    let e: Option<Door> = Some(Door { a: 2, b: 0 })
    print("end")"#,
        "shut 1\nend\nshut 2\n",
    ),
];

/// A payload that rides in a union as two words is released and copied by its own type, whatever
/// the union and wherever it lies.
#[test]
fn a_payload_of_two_words_is_released_and_copied() {
    let dir = common::scratch("two-words");
    for (shape, top, body, want) in PAYLOADS {
        let file = dir.join("s.vyrn");
        let source = format!(
            "{PAYLOAD_HEAD}{top}\nfn main() -> Int64 {{\n    let t = \"captured\\{{1}}\"\n    {body}\n    return 0\n}}\n"
        );
        prints(&file, &source, shape, want);
    }
}

/// Runs `source` as `file` under the leak check: it prints `want` and nothing else.
fn prints(file: &Path, source: &str, shape: &str, want: &str) {
    std::fs::write(file, source).unwrap();
    let run = Command::new(env!("CARGO_BIN_EXE_vyrn"))
        .env("VYRN_LEAK_CHECK", "1")
        .arg("run")
        .arg(file)
        .output()
        .expect("vyrn run");
    let out = String::from_utf8_lossy(&run.stdout).replace("\r\n", "\n");
    let err = String::from_utf8_lossy(&run.stderr);
    assert_eq!(
        (run.status.code(), out.as_str(), err.as_ref()),
        (Some(0), want, ""),
        "{shape}"
    );
}

/// A container whose `at` reads its index more than once, so a call written as
/// the index is bound where the element is read.
const INDEX_HEAD: &str = r#"import { print } from "std/io"

type Kept = { xs: Array<Int64> }

impl Index for Kept {
    fn at(read self, i: Array<Int64>) -> read Int64 { return self.xs[i[0] * i.length] }
}

type Names = { xs: Array<String> }

impl Index for Names {
    fn at(read self, i: Array<Int64>) -> read String { return self.xs[i[0] * i.length] }
}

type Pair = { a: Int64, b: Int64 }

fn arr(n: Int64) -> Array<Int64> { return [n] }

fn some(n: Int64) -> Option<Int64> { return if n < 0 { None } else { Some(n) } }
"#;

/// Each place that runs an expression on one path only: its name, the
/// statements of `main` and what they print.
const PATHS: &[(&str, &str, &str)] = &[
    (
        "the right side of `&&` and `||`",
        r#"for c in [true, false] {
        let or = c || (k[arr(1)] == 6 && k[arr(2)] == 7)
        print("\{c && k[arr(0)] == 5} \{or}")
    }"#,
        "true true\nfalse true\n",
    ),
    (
        "the condition of a `while`",
        r#"let mut i = 0
    while i < 9 && k[arr(i)] != 7 { i += 1 }
    while k[arr(i)] != 5 { i -= 1 }
    print(i)"#,
        "0\n",
    ),
    (
        "an `if` value",
        r#"for c in [true, false] {
        let x = if c { k[arr(0)] } else { k[arr(1)] }
        let s = if c { names[arr(0)] } else { "none" }
        print("\{x} \{s}")
    }"#,
        "5 ab\n6 none\n",
    ),
    (
        "an arm of a `match` on a union",
        r#"for n in [1, -1] {
        let x = match some(n) { Some(i) => k[arr(i)], None => k[arr(0)] }
        print("\{x} \{some(n) ?? k[arr(2)]}")
    }"#,
        "6 1\n5 7\n",
    ),
    (
        "an arm of a `match` on a number",
        r#"for n in 0..4 {
        let x = match n { 0 => k[arr(0)], 1 | 2 => k[arr(1)], _ => k[arr(2)] }
        let y = match n { _ => k[arr(2)] }
        print("\{x} \{y}")
    }"#,
        "5 7\n6 7\n6 7\n7 7\n",
    ),
    (
        "the arm of a `match` on a record",
        r#"let p = Pair { a: 0, b: 1 }
    let x = match p { Pair { a, b } => k[arr(a)] + k[arr(b)] }
    print(x)"#,
        "11\n",
    ),
    (
        "one path within another",
        r#"for c in [true, false] {
        let x = if c {
            match some(1) { Some(i) => if i > 0 && k[arr(i)] == 6 { k[arr(0)] } else { 0 }, None => 1 }
        } else { k[arr(1)] }
        print(x)
    }"#,
        "5\n6\n",
    ),
    (
        "the expression body of a lambda",
        r#"let f: fn(Int64) -> Int64 = i -> k[arr(i)]
    print(f(1))"#,
        "6\n",
    ),
];

/// What an expression makes on one path is freed at the end of that path.
#[test]
fn what_one_path_makes_ends_with_the_path() {
    let dir = common::scratch("one-path");
    for (shape, body, want) in PATHS {
        let source = format!(
            "{INDEX_HEAD}\nfn main() -> Int64 {{\n    let k = Kept {{ xs: [5, 6, 7] }}\n    let names = Names {{ xs: [\"a\" + \"b\"] }}\n    {body}\n    return names.xs.length - 1\n}}\n"
        );
        prints(&dir.join("s.vyrn"), &source, shape, want);
    }
}

/// Containers a function makes, and a call that counts how often it runs.
const RESULT_HEAD: &str = r#"import { print } from "std/io"

type Words = { xs: Array<String>, n: Int64 }

impl Index for Words {
    fn at(read self, i: Int64) -> read String { return self.xs[i % self.xs.length] }
}

protocol Try { fn tryAt(read self, i: Int64) -> read Option<String> }

impl Try for Words {
    fn tryAt(read self, i: Int64) -> read Option<String> {
        if i >= self.xs.length { return None }
        return Some(self.xs[i])
    }
}

type Slab<T> = { vals: Array<T> }

impl<T> Index for Slab<T> {
    fn at(read self, i: Int64) -> read T { return self.vals[i % self.vals.length] }
}

protocol Rows { fn row(read self, i: Int64) -> read Words }

impl Rows for Slab<Words> {
    fn row(read self, i: Int64) -> read Words { return self.vals[i] }
}

type Box = { w: Words }

fn words(s: String) -> Words { return Words { xs: [s + "0", s + "1"], n: 2 } }

fn boxed() -> Box { return Box { w: words("b") } }

fn slab() -> Slab<Words> { return Slab { vals: [words("s"), words("t")] } }

fn none() -> Option<String> { return None }

fn opt(n: Int64) -> Option<Words> { return if n < 3 { Some(words("u\{n}")) } else { None } }

fn sum(n: Int64) -> Option<String> { return Some("v\{n}" + opt(n)?[1] + opt(n + 1)?[0]) }

fn parts(n: Int64) -> Option<Array<String>> { return Some(["v\{n}", opt(n)?[1], opt(n + 1)?[0]]) }

fn hole(n: Int64) -> Option<String> { return Some("\{"v" + "\{n}"} \{opt(n)?[1]} \{opt(n + 1)?[0]}") }

fn returned() -> String { return words("r")[1] }

fn keep(s: consume String) -> Int64 { return s.byteLength }

let mut calls = 0

fn next(n: Int64) -> Int64 {
    calls += 1
    return n
}
"#;

/// Each way to index what no name holds: its name, the statements of `main`
/// and what they print.
const RESULTS: &[(&str, &str, &str)] = &[
    (
        "read in place",
        r#"print("\{words("a")[1]} \{words("ab")[0].byteLength} \{words("a")[0] == "a0"}")"#,
        "a1 3 true\n",
    ),
    (
        "bound, assigned, stored, handed over and returned",
        r#"let mut t = words("a")[1]
    print(t)
    t = words("c")[0]
    let xs = [words("d")[1], t]
    print("\{xs[0]} \{xs[1]} \{keep(words("ee")[0])} \{returned()}")"#,
        "a1\nd1 c0 3 r1\n",
    ),
    (
        "a field of a result, a record written there, and an `if`",
        r#"print(boxed().w[1])
    print(Box { w: words("f") }.w[0])
    print((if s > 0 { words("g") } else { words("h") })[0])"#,
        "b1\nf0\ng0\n",
    ),
    (
        "an element of an element, of a generic container too",
        r#"print("\{slab()[1][0]} \{slab()[0].xs[1]}")
    let kept = slab()
    print(kept[0][1])"#,
        "t0 s1\ns1\n",
    ),
    (
        "an element of what a projection with a name yields",
        r#"let kept = slab()
    print("\{kept.row(next(1))[0]} \{calls} \{slab().row(0)[1]}")"#,
        "t0 1 s1\n",
    ),
    (
        "on one path",
        r#"for i in 0..2 {
        let x = if i == 0 { words("i")[i] } else { "no" }
        let y = match i { 0 => words("j")[1], _ => none() ?? words("k")[i] }
        print("\{x} \{y} \{i == 1 && words("l")[i] == "l1"}")
    }"#,
        "i0 j1 false\nno k1 true\n",
    ),
    (
        "in the condition of a loop and in a lambda",
        r#"let mut i = 0
    while words("m")[i] != "m1" { i += 1 }
    let f: fn(Int64) -> String = n -> words("n")[n]
    print("\{i} \{f(1)}")"#,
        "1 n1\n",
    ),
    (
        "an optional place",
        r#"for i in 1..3 {
        if let Some(x) = words("o").tryAt(i) { print(x) } else { print("none") }
    }"#,
        "o1\nnone\n",
    ),
    (
        "after a `?`, while an earlier operand is held",
        r#"for n in 1..4 {
        let last = match parts(n) { Some(p) => p[0] + p[1] + p[2], None => "none" }
        print("\{sum(n) ?? "none"} \{hole(n) ?? "none"} \{last}")
    }"#,
        "v1u11u20 v1 u11 u20 v1u11u20\nnone none none\nnone none none\n",
    ),
    (
        "an index with an effect runs once",
        r#"let rows = [words("p"), words("q")]
    print("\{rows[next(1)][0]} \{calls}")
    print("\{slab()[next(1)][next(1)]} \{calls}")"#,
        "q0 1\nt1 3\n",
    ),
];

/// A place read out of a value that no name holds: the value lives to the end of
/// its scope, and each index runs once.
#[test]
fn the_result_of_a_call_is_indexed() {
    let dir = common::scratch("index-a-result");
    for (shape, body, want) in RESULTS {
        let source = format!(
            "{RESULT_HEAD}\nfn main() -> Int64 {{\n    let s = 1\n    {body}\n    return s - 1\n}}\n"
        );
        prints(&dir.join("s.vyrn"), &source, shape, want);
    }
}

/// A user's container in a user's container, and calls that change a name an
/// index before them reads.
const ORDER_HEAD: &str = r#"import { print } from "std/io"

type Row = { xs: Array<Int64> }

impl Index for Row {
    fn at(read self, i: Int64) -> read Int64 { return self.xs[i % self.xs.length] }
}

impl IndexStore for Row {
    fn atSet(modify self, i: Int64) -> modify Int64 { return self.xs[i % self.xs.length] }
}

type Grid = { list: Array<Row> }

impl Index for Grid {
    fn at(read self, i: Int64) -> read Row { return self.list[i] }
}

impl IndexStore for Grid {
    fn atSet(modify self, i: Int64) -> modify Row { return self.list[i] }
}

protocol Cell { fn cell(read self, i: Int64, j: Int64) -> read Int64 }

impl Cell for Grid {
    fn cell(read self, i: Int64, j: Int64) -> read Int64 { return self.list[j].xs[i] }
}

type Book = { keys: Array<String>, rows: Array<Row> }

impl Index for Book {
    fn at(read self, k: String) -> read Row {
        let first = self.keys[0] == k
        let second = self.keys[1] == k
        return self.rows[if first { 0 } else if second { 1 } else { 2 }]
    }
}

let mut k = 0

fn next() -> Int64 {
    k += 1
    return k
}

fn bump(n: modify Int64) -> Int64 {
    n += 1
    return n
}

fn up(n: modify Int64) { n += 9 }

fn grid() -> Grid {
    k = 0
    return Grid { list: [Row { xs: [1, 2] }, Row { xs: [3, 4] }] }
}

fn show(g: Grid) { print("\{g.list[0].xs[0]} \{g.list[0].xs[1]} \{g.list[1].xs[0]} \{g.list[1].xs[1]}") }
"#;

/// Each way to write an index and then a call that changes it: its name, the
/// statements of `main` and what they print.
const ORDERS: &[(&str, &str, &str)] = &[
    (
        "read",
        r#"let g = grid()
    print("\{g[k][next()]}")
    k = 0
    print("\{g.list[k].xs[next()]} \{grid()[k][next()]}")
    k = 0
    print("\{g.list[k][next()]} \{g.cell(k, next() - 1)}")
    let mut n = 0
    print("\{g[n][bump(n)]}")"#,
        "2\n2 2\n2 4\n2\n",
    ),
    (
        "stored",
        r#"let mut g = grid()
    g[k][next()] = 7
    show(g)
    g = grid()
    g.list[k].xs[next()] = 7
    show(g)"#,
        "1 7 3 4\n1 7 3 4\n",
    ),
    (
        "stored with an operator, and pushed",
        r#"let mut g = grid()
    g[k].xs[next()] += 5
    show(g)
    g = grid()
    g.list[k].xs[next()] += 5
    show(g)
    k = 0
    let mut deep: Array<Array<Array<Int64>>> = [[[1], [2]], [[3], [4]]]
    deep[k][next()].push(9)
    print("\{deep[0][1].length} \{deep[1][1].length}")"#,
        "1 7 3 4\n1 7 3 4\n2 1\n",
    ),
    (
        "passed as `modify`",
        r#"let mut g = grid()
    up(g[k].xs[next()])
    show(g)
    g = grid()
    up(g.list[k][next()])
    show(g)"#,
        "1 11 3 4\n1 11 3 4\n",
    ),
    (
        "a name that owns its text, which the index only reads",
        r#"let b = Book { keys: ["x" + "1", "y" + "1"], rows: grid().list }
    let key = "y" + "1"
    print("\{b[key][0]} \{b[key][next()]} \{key}")"#,
        "3 4 y1\n",
    ),
];

/// The indices of a place run in the order they are written, a name among them
/// too: a call after it that changes the name changes no index before it.
#[test]
fn the_indices_of_a_place_run_in_order() {
    let dir = common::scratch("index-order");
    for (shape, body, want) in ORDERS {
        let source = format!("{ORDER_HEAD}\nfn main() -> Int64 {{\n    {body}\n    return 0\n}}\n");
        prints(&dir.join("s.vyrn"), &source, shape, want);
    }
}

/// A conversion to the type a value already has is no step, but one of a mutable name is its
/// value from before what stands after it writes the name.
#[test]
fn a_conversion_to_its_own_type_reads_before_a_later_write() {
    let source = r#"import { print } from "std/io"

fn inc(n: modify Int64) -> Int64 {
    n += 1
    return n
}

fn add(a: Int64, b: Int64) -> Int64 { return a * 100 + b }

fn main() -> Int64 {
    let mut m = 5
    let sum = add(Int64(m), inc(m))
    let pair = [Int64(m), inc(m)]
    print("\{sum} \{pair[0]} \{pair[1]} \{Int64(m) * 10 + inc(m)}")
    return 0
}
"#;
    let dir = common::scratch("conversion-before-write");
    prints(&dir.join("s.vyrn"), source, "a conversion", "506 6 7 78\n");
}

/// `blackBox` of a name is that name: a statement, an operand or an arm of it
/// frees nothing, and `blackBox` of a new value frees that value once.
const HANDED_BACK: &str = r#"type Row = { s: String, xs: Array<String> }

fn text(i: Int64) -> String { return "s\{i}" }
fn size(s: String) -> Int64 { return s.byteLength }
fn grow(xs: modify Array<Int64>) { xs.push(1) }

test "a name" {
    let mut xs: Array<Int64> = [0, 2]
    grow(xs)
    blackBox(xs)
    grow(xs)
    if xs.length > 1 { blackBox(blackBox(xs)) }
    let same = blackBox(xs)
    assert(same.length == 4)
}

test "a part" {
    let row = Row(text(1), [text(2)])
    blackBox(row.s)
    blackBox(row.xs[0])
    blackBox(row)
    for x in row.xs { blackBox(x) }
    assert(size(blackBox(row.s)) == 2)
}

test "a new value" {
    blackBox(text(1))
    blackBox(blackBox(text(1)))
    assert(size(blackBox(text(1))) == 2)
}

test "an arm" {
    let row: Option<String> = Some(text(1))
    match row { Some(s) => blackBox(s), None => {} }
    match row { Some(s) => s, None => "" }
}

test "a match" {
    let row: Option<String> = Some(text(1))
    match blackBox(row) { Some(s) => assert(size(s) == 2), None => assert(false) }
    match blackBox(Some(text(1))) { Some(s) => assert(size(s) == 2), None => {} }
    if let Some(s) = blackBox(row) { blackBox(s) }
    let part = [Some(text(2)), None]
    let same = blackBox(part[0])
    assert((same ?? "").byteLength == 2 && (blackBox(row) ?? "").byteLength == 2)
    let count: Option<Int64> = Some(3)
    assert(match blackBox(count) { Some(n) => n, None => 0 } == 3)
}
"#;

/// Neither an unnamed result that is its argument nor a borrowed arm is freed.
#[test]
fn a_call_that_hands_its_argument_back_frees_nothing() {
    let dir = common::scratch("handed-back");
    let file = dir.join("s.vyrn");
    std::fs::write(&file, HANDED_BACK).unwrap();
    let run = Command::new(env!("CARGO_BIN_EXE_vyrn"))
        .env("VYRN_LEAK_CHECK", "1")
        .arg("test")
        .arg(&file)
        .output()
        .expect("vyrn test");
    let out = String::from_utf8_lossy(&run.stdout);
    let err = String::from_utf8_lossy(&run.stderr);
    assert!(out.contains("5 passed, 0 failed"), "{out}{err}");
}

const UNUSED: &str = r#"import { print } from "std/io"

fn text(i: Int64) -> String { return "s\{i}" }

fn whole(o: Option<String>, n: Int64) -> Option<Int64> {
    let c = text(4)
    match o { Some(s) => text(2), None => {} }
    match o { Some(s) => {} None => text(3) }
    match o { Some(s) => c, None => text(5) }
    match o { Some(s) => s, None => c }
    match n { 1 => c, 2 => text(6), _ => text(7) }
    match (n, 1) { (a, b) => text(a + b) }
    match o {
        Some(s) => match n { 1 => c, _ => if n > 1 { c } else { text(8) } },
        None => text(9),
    }
    if n > 1 { c } else { text(3) }
    match o { Some(s) => part(n)?, None => c }
    print(c)
    return Some(n)
}

fn part(n: Int64) -> Option<String> { return if n > 1 { Some(text(n)) } else { None } }

fn main() -> Int64 {
    let made: Option<String> = Some(text(1))
    print("\{whole(made, 1) ?? 0} \{whole(made, 2) ?? 0} \{whole(None, 1) ?? 0} \{whole(None, 3) ?? 0}")
    return 0
}
"#;

/// Nothing takes the value of a `match` or an `if` written as a statement: a
/// value an arm makes ends with the arm, and a name it yields stays.
#[test]
fn a_match_as_a_statement_takes_nothing() {
    let dir = common::scratch("unused-match");
    let want = "s4\ns4\ns4\n0 2 1 3\n";
    prints(&dir.join("s.vyrn"), UNUSED, "unused", want);
}

const CHANGE_HEAD: &str = r#"import { print } from "std/io"

type User = { name: String, age: Int64 }
type Team = { lead: User, rows: Array<User>, days: Array<Int64>, best: Option<User> }

fn text(i: Int64) -> String { return "s\{i}" }
fn user(i: Int64) -> User { return User(text(i), i) }
fn team() -> Team { return Team(user(1), [user(2)], [3], Some(user(4))) }
fn change(u: modify User) { u.name = text(9) }
fn grow(xs: modify Array<Int64>) { let mut i = 0 while i < 50 { xs.push(i) i += 1 } }
"#;

/// Each way to change a value got out of a place: its name, the statements of
/// `main` and what they print.
const CHANGES: &[(&str, &str, &str)] = &[
    (
        "copied",
        r#"let t = team()
    let mut u = t.rows[0].copy()
    u.age = 7
    change(u)
    let mut lead = t.lead.copy()
    lead.name = text(8)
    print("\{t.rows[0].name} \{t.rows[0].age} \{u.name} \{u.age} \{t.lead.name} \{lead.name}")
    let mut days = t.days.copy()
    grow(days)
    days[0] = 5
    print("\{t.days[0]} \{t.days.length} \{days[0]} \{days.length}")
    if let Some(v) = t.best {
        let mut u = v.copy()
        change(u)
        print("\{v.name} \{u.name}")
    }"#,
        "s2 2 s9 7 s1 s8\n3 1 5 51\ns4 s9\n",
    ),
    (
        "taken",
        r#"let mut t = team()
    let mut u = consume t.lead
    change(u)
    let mut days = consume t.days
    grow(days)
    print("\{u.name} \{days.length} \{t.rows[0].name}")"#,
        "s9 51 s2\n",
    ),
    (
        "in place",
        r#"let mut t = team()
    t.rows[0].age = 7
    change(t.rows[0])
    grow(t.days)
    print("\{t.rows[0].name} \{t.rows[0].age} \{t.days.length}")"#,
        "s9 7 51\n",
    ),
    (
        "numbers alone",
        r#"let rows = [(1, 2)]
    let mut u = rows[0]
    u.0 = 7
    print("\{rows[0].0} \{u.0}")"#,
        "1 7\n",
    ),
];

/// A change of a copy, or of a value taken out of its place, stays there, and
/// each buffer is freed once. A change through a second name of the place is
/// refused (`a_change_through_a_second_name_is_refused`).
#[test]
fn a_change_reaches_one_owner() {
    let dir = common::scratch("one-owner");
    for (shape, body, want) in CHANGES {
        let source =
            format!("{CHANGE_HEAD}\nfn main() -> Int64 {{\n    {body}\n    return 0\n}}\n");
        prints(&dir.join("s.vyrn"), &source, shape, want);
    }
}

/// Each value is built by a call whose closure reads the value it replaces.
const REPLACED: &str = r#"import { print } from "std/io"

type Row = { name: String, xs: Array<String> }
fn made(n: Int64, f: fn(Int64) -> Int64) -> Array<Int64> { return [f(0), f(1), n] }
fn names(n: Int64, f: fn(Int64) -> String) -> Array<String> { return [f(0), f(1), "\{n}"] }
fn both(xs: Array<String>, f: fn(Int64) -> String) -> Array<String> { return [xs[1] + "b", f(0)] }
fn maybe(f: fn(Int64) -> Int64) -> Option<Array<Int64>> { return Some([f(0), f(1)]) }
fn chained(n: Int64) -> Option<Int64> {
    let mut a = [n, 2]
    for step in 0..3 { a = maybe(i -> a[i] * 2)? }
    return Some(a[0])
}
fn main() -> Int64 {
    let mut a = made(3, i -> i)
    for step in 0..10 {
        a = made(3, i -> a[i] + 1)
        a = made(3, i -> {
            let x = a[i]
            return x + 1
        })
    }
    let mut s = names(2, i -> "s\{i}")
    for step in 0..4 {
        s = names(2, i -> s[i] + "x")
        s = names(2, i -> s[i].copy())
        s = both(s, i -> s[i] + "c")
        s = if step > 1 { names(1, i -> s[i] + "t") } else { names(1, i -> "e\{i}") }
    }
    let mut r = Row { name: "r\{1}", xs: names(2, i -> "q\{i}") }
    for step in 0..3 {
        r.xs = names(2, i -> r.xs[i] + r.name)
        r = Row { name: r.name + "z", xs: names(2, i -> r.xs[i] + "k") }
    }
    print("\{a[0]} \{s[0]} \{s[1]} \{r.xs[0]} \{r.name} \{chained(1) ?? 0}")
    return 0
}
"#;

/// A closure hands back nothing it captured, so a store whose value a call builds from one frees
/// what it replaces.
#[test]
fn a_value_its_own_closure_reads_is_freed_when_it_is_replaced() {
    let dir = common::scratch("closure-replaces");
    let file = dir.join("s.vyrn");
    std::fs::write(&file, REPLACED).unwrap();
    let run = Command::new(env!("CARGO_BIN_EXE_vyrn"))
        .env("VYRN_LEAK_CHECK", "1")
        .arg("run")
        .arg(&file)
        .output()
        .expect("vyrn run");
    let out = String::from_utf8_lossy(&run.stdout).replace("\r\n", "\n");
    let err = String::from_utf8_lossy(&run.stderr);
    assert_eq!(
        (run.status.code(), out.as_str(), err.as_ref()),
        (Some(0), "20 e0xctxbt e1xbtxct q0r1kr1zkr1zzk r1zzz 8\n", "")
    );
}

const OPERANDS: &str = r#"import { print } from "std/io"
type P = { a: Int64, b: Int64 }
type Q = { a: Int64 }
type U = P | Q
fn inc(x: modify Int64) -> Int64 { x = x + 1 return x }
fn two(a: Int64, b: Int64) -> Int64 { return a * 10 + b }
fn app(s: modify String) -> Int64 { s = s + "z" return 2 }
fn show(s: String, n: Int64) -> String { return "\{s}\{n}" }
fn bump(p: modify P) -> Int64 { p.a += 1 return p.a }
fn sum(p: P, n: Int64) -> Int64 { return p.a * 10 + n }
fn first(f: fn(Int64) -> Int64, n: Int64) -> Int64 { return f(n) }
fn last(n: Int64, f: fn(Int64) -> Int64) -> Int64 { return f(n) }
fn param(x: modify Int64) -> Int64 { return x + inc(x) }
protocol More { fn more(modify self, n: Int64) -> Int64
    fn get(self, n: Int64) -> Int64 }
impl More for Q {
    fn more(modify self, n: Int64) -> Int64 { self.a += n return self.a }
    fn get(self, n: Int64) -> Int64 { return self.a * 10 + n }
}
fn operators() -> Unit {
    let mut m = 5
    let sum = m + inc(m)
    let less = m < inc(m)
    let negated = -m + inc(m)
    let nested = m + (m + inc(m)) + inc(m)
    m = m + inc(m)
    m += inc(m)
    print("\{sum} \{less} \{negated} \{nested} \{m} \{param(m)} \{two(m, two(m, inc(m)))}")
}
fn literals() -> Unit {
    let mut m = 5
    let r = P { a: m, b: inc(m) }
    let xs = [m, inc(m), m]
    let t = (m, inc(m))
    let ks: Map<Int64, Int64> = [m: inc(m)]
    let u: U = P { a: m, b: inc(m) }
    let o = (Some(m), inc(m))
    let s = match u { P(a, b) => two(a, b), Q(_) => 0 }
    print("\{two(r.a, r.b)} \{xs[0]}\{xs[1]}\{xs[2]} \{t.0}\{t.1} \{ks[8] ?? 0} \{s} \{o.0 ?? 0}")
}
fn calls() -> Unit {
    let mut m = 5
    let mut p = P { a: 1, b: 0 }
    let mut q = Q { a: 1 }
    let whole = sum(p, bump(p))
    let read = q.get(q.more(1))
    let captured = first(x -> x + m, inc(m))
    let after = last(inc(m), x -> x + m)
    let none: Option<Int64> = None
    print("\{whole} \{read} \{captured} \{after} \{m + (none ?? inc(m))}")
}
fn places() -> Unit {
    let mut m = 0
    let g = [[1, 2], [3, 4]]
    let picked = g[m][inc(m)]
    let mut xs: Array<Int64> = [1, 2, 3, 4]
    xs[m] = inc(m)
    xs[m] += inc(m)
    let passed = two(inc(xs[m]), inc(m))
    let mut rows: Array<Array<Int64>> = [[1], [2]]
    m = 0
    rows[m].push(inc(m))
    let mut held: Map<Int64, Array<Int64>> = [0: [1], 1: [2]]
    m = 0
    held.getOrInsert(m, []).push(inc(m))
    xs.push(xs.pop() ?? 0)
    print("\{picked} \{xs[1]} \{xs[2]} \{passed} \{rows[0].length} \{rows[1].length}")
    print("\{(held[0] ?? []).length} \{(held[1] ?? []).length} \{xs.length}")
}
fn main() -> Int64 {
    operators()
    literals()
    calls()
    places()
    let mut s = "a\{1}"
    print(show(s.copy(), app(s)))
    return 0
}
"#;

/// The operands of an expression are evaluated in written order, so one that names a local reads
/// it before a later one changes it.
#[test]
fn an_operand_is_read_before_a_later_one_changes_it() {
    let dir = common::scratch("operands");
    let want = "11 true 1 35 43 87 925\n56 677 78 9 100 10\n12 12 11 14 15\n\
                2 2 6 54 2 1\n2 1 4\na12\n";
    prints(&dir.join("s.vyrn"), OPERANDS, "operands", want);
}

/// A stream that ends, is left or is closed unread frees its step and what the step
/// captured, through every wrapper around it.
#[test]
fn a_stream_frees_what_its_step_captured() {
    let src = r#"
import { print } from "std/io"
import { unfold, fromArray, take } from "std/stream"
fn main() -> Int64 {
    let tag = "a\{1}"
    let words = ["x\{2}", "y\{3}", "z\{4}"]
    for w in take(fromArray(words).map(w -> w + tag).filter(w -> w != tag), 2) {
        print(w)
    }
    for n in unfold(0, c -> Some(tag.byteLength)).map(n -> n + tag.byteLength) {
        print(n)
        break
    }
    close(unfold(0, c -> Some(tag.copy())))
    print(tag)
    return 0
}
"#;
    let dir = common::scratch("stream-captures");
    let file = dir.join("main.vyrn");
    std::fs::write(&file, src).unwrap();
    let mut run = common::vyrn();
    run.arg("run").arg(&file).env("VYRN_LEAK_CHECK", "1");
    let out = run.output().expect("vyrn run");
    assert_eq!(common::norm(&out.stdout), "x2a1\ny3a1\n4\na1\n");
    assert_eq!(common::norm(&out.stderr), "");
}

const LENT_CONSTANT: &str = r#"import { print } from "std/io"
type R = { s: String, xs: Array<String> }
type Full = { s: String }
type Bare = { n: Int64 }
type U = Full | Bare
fn text(s: modify String) -> Unit { s = s + "z" }
fn constant(s: modify String) -> Unit { s = "b" }
fn list(xs: modify Array<String>) -> Unit { xs = ["n\{1}", "n\{2}"] }
fn entry(m: modify Map<String, String>) -> Unit { m["k\{1}"] = "v\{1}" }
fn record(r: modify R) -> Unit { r = R { s: "r\{1}", xs: ["x\{1}"] } }
fn option(o: modify Option<String>) -> Unit { o = Some("o\{1}") }
fn union(u: modify U) -> Unit { u = Full { s: "u\{1}" } }
fn left(n: Int64) -> Int64 {
    let mut s = "a"
    if n == 0 { return 0 }
    text(s)
    if n == 1 { return s.byteLength }
    constant(s)
    return s.byteLength
}
fn main() -> Int64 {
    let mut s = "a"
    while s.byteLength < 4 { text(s) }
    let mut once = ""
    if s == "azzz" { text(once) } else { constant(once) }
    let mut again = "a"
    text(again)
    again = "c"
    text(again)
    let taken = again
    let mut xs: Array<String> = []
    list(xs)
    let mut m: Map<String, String> = [:]
    entry(m)
    let mut r = R { s: "a", xs: [] }
    record(r)
    let mut part = R { s: "a", xs: [] }
    text(part.s)
    let mut o: Option<String> = None
    option(o)
    let mut u: U = Bare { n: 1 }
    union(u)
    print("\{s} \{once} \{taken} \{xs.length} \{m.length} \{r.s} \{part.s} \{o ?? ""}")
    print("\{left(0)}\{left(1)}\{left(2)}")
    return 0
}
"#;

/// A name that starts with a constant owns what a `modify` call leaves in it.
#[test]
fn a_constant_a_modify_call_replaces_is_freed() {
    let dir = common::scratch("lent-constant");
    let want = "azzz z cz 2 1 r1 az o1\n021\n";
    prints(&dir.join("s.vyrn"), LENT_CONSTANT, "a lent constant", want);
}

/// Two tasks read module state declared without `mut` across their waits.
const LENT_ACROSS_WAITS: &str = r#"import { print } from "std/io"
import { Duration } from "std/time/duration"
import { sleep, join } from "std/task"
type R = { names: Array<String>, m: Map<String, Int64> }
let g = R { names: ["ada\{1 + 1}", "grace"], m: ["a": 1] }
let t = "text\{3 + 4}"
fn f(r: R, s: String, ms: Int64) -> String {
  let mut out = ""
  for n in r.names { await sleep(Duration.millis(ms))
    out = out + n + s }
  return out + (r.m["a"] ?? 0).toString()
}
fn bg() -> Int64 { print(await f(g, t, 2))
return 0 }
export fn main() -> Int64 {
  let b = fork bg()
  let a = g.names
  print(await f(g, t, 1))
  print(await f(g, t, 1))
  await join(b)
  print(a[0])
  return 0
}
"#;

/// Nothing stores into module state without `mut`, so a borrow of it lasts
/// across an `await` and is read where it lies.
#[test]
fn module_state_without_mut_is_read_across_waits() {
    let dir = common::scratch("lent-across-waits");
    let want = "ada2text7gracetext71\nada2text7gracetext71\nada2text7gracetext71\nada2\n";
    prints(
        &dir.join("s.vyrn"),
        LENT_ACROSS_WAITS,
        "state lent across waits",
        want,
    );
}

/// A type whose `impl Owned` is generic.
const HELD: &str = r#"import { print } from "std/io"
import { Duration } from "std/time/duration"
import { sleep } from "std/task"
type Held<T> = { xs: Array<T> }
impl<T> Owned for Held<T> {
    fn release(consume self) { print("\{self.xs.length} gone") }
}
fn held<T>(xs: consume Array<T>) -> Held<T> { return Held { xs: xs } }
fn size<T>(h: Held<T>) -> Int64 { return h.xs.length }
fn nap() {
    await sleep(Duration.millis(1))
    print("nap")
}
let mut state: Array<Held<String>> = []
"#;

/// The generic release of a value that no `let` of its type names runs: a temporary's, a
/// result's nobody takes, and that of what a store replaces.
#[test]
fn a_generic_release_runs_for_a_value_no_binding_names() {
    let dir = common::scratch("unnamed-releases");
    for (at, (main, want)) in [
        (
            r#"let n = size(held(["a", "b"])) print("\{n}")"#,
            "2 gone\n2\n",
        ),
        (
            r#"let n = held(["a", "b"]).xs.length print("\{n}")"#,
            "2 gone\n2\n",
        ),
        (r#"for i in 0..2 { held(["a"]) }"#, "1 gone\n1 gone\n"),
        (r#"state = [held(["a"])] state = []"#, "1 gone\n"),
        ("fork nap()", "nap\n"),
    ]
    .into_iter()
    .enumerate()
    {
        let source = format!("{HELD}fn main() -> Int64 {{ {main} return 0 }}\n");
        prints(&dir.join(format!("r{at}.vyrn")), &source, main, want);
    }
}

/// Values made of parts, where a later part returns or waits.
const LEFT_BEFORE_A_PART: &str = r#"import { print } from "std/io"
import { Duration } from "std/time/duration"
import { cancel, sleep } from "std/task"
type O = { a: Option<String>, b: String }
fn rep(n: Int64) -> String { return "a".repeat(n) }
fn opt(n: Int64) -> Option<String> { return if n > 2 { None } else { Some("o".repeat(n)) } }
fn late(n: Int64) -> Option<String> {
  await sleep(Duration.millis(5))
  return opt(n)
}
fn tag(parts: Array<String>, holes: consume Array<Value>) -> String {
  return match holes[1] { StrVal(s) => s.copy(), IntVal(_) => "int", BoolVal(_) => "bool" }
}
fn template(n: Int64) -> Option<String> { return Some(tag"\{rep(n)}\{opt(n)?}") }
fn array(n: Int64) -> Option<String> {
  let x = [[rep(n)], [opt(n)?], [rep(n)]]
  return Some(x[1][0] + x[2][0])
}
fn record(n: Int64) -> Option<String> {
  let x = O { a: Some(rep(n)), b: opt(n)? }
  return Some(x.b.copy())
}
fn tuple(n: Int64) -> Option<String> {
  let x = ([rep(n)], opt(n)?)
  return Some(x.1.copy())
}
fn waits(n: Int64) -> Option<String> {
  let x = [Some(rep(n)), Some(await late(n)?), Some(rep(n))]
  return x[1].copy()
}
fn main() -> Int64 {
  for n in [1, 3] {
    print(template(n) ?? "none")
    print(array(n) ?? "none")
    print(record(n) ?? "none")
    print(tuple(n) ?? "none")
    print(await waits(n) ?? "none")
  }
  let t = fork waits(1)
  await sleep(Duration.millis(1))
  cancel(t)
  await sleep(Duration.millis(10))
  return 0
}
"#;

/// A part made before one that may leave the function has storage of its own, freed
/// where the function leaves.
#[test]
fn a_part_before_an_early_return_is_freed() {
    let dir = common::scratch("left-before-a-part");
    let want = "o\noa\no\no\no\nnone\nnone\nnone\nnone\nnone\n";
    prints(
        &dir.join("s.vyrn"),
        LEFT_BEFORE_A_PART,
        "an early return",
        want,
    );
}

/// A lambda and a case with its own release, before a part that returns.
const HELD_BEFORE_A_PART: &str = r#"import { print } from "std/io"
type Quiet = {}
type Loud = { n: Int64 }
type Q = Quiet | Loud
impl Owned for Quiet { fn release(consume self) { print("released") } }
type F = { f: fn() -> String, b: String }
type C = { q: Q, b: String }
fn rep(n: Int64) -> String { return "a".repeat(n) }
fn opt(n: Int64) -> Option<String> { return if n > 2 { None } else { Some("o".repeat(n)) } }
fn lambda(n: Int64) -> Option<String> {
  let s = rep(n)
  let x = F { f: () -> s.copy(), b: opt(n)? }
  return Some(x.b.copy())
}
fn case(n: Int64) -> Option<String> {
  let x = C { q: Quiet, b: opt(n)? }
  return Some(x.b.copy())
}
fn main() -> Int64 {
  for n in [1, 3] {
    print(lambda(n) ?? "none")
    print(case(n) ?? "none")
  }
  return 0
}
"#;

/// A `?` releases a lambda and a case that stand before it in the same value.
#[test]
fn an_early_return_releases_a_lambda_and_a_case() {
    let dir = common::scratch("held-before-a-part");
    let want = "o\nreleased\no\nnone\nreleased\nnone\n";
    prints(
        &dir.join("s.vyrn"),
        HELD_BEFORE_A_PART,
        "a lambda before an early return",
        want,
    );
}

/// A field taken out and only read.
const TAKEN_TO_READ: &str = r#"import { print } from "std/io"
type R = { a: String, b: String }
fn rep(n: Int64) -> String { return "a".repeat(n) }
fn opt(n: Int64) -> Option<String> { return if n > 2 { None } else { Some("o".repeat(n)) } }
fn read(a: String, b: String) -> String { return a + b }
fn lent(n: Int64) -> Option<String> {
  let r = R { a: rep(n), b: "b".repeat(n) }
  let t = read(consume r.a, opt(n)?)
  return Some(t + r.b)
}
fn compared(n: Int64) -> String {
  let r = R { a: rep(n), b: "b".repeat(n) }
  if (consume r.a) == "a" {
    return "one"
  }
  return r.b.copy()
}
fn main() -> Int64 {
  for n in [1, 3] {
    print(lent(n) ?? "none")
    print(compared(n))
  }
  return 0
}
"#;

/// `consume r.a` where a value is read is freed after the read.
#[test]
fn a_field_taken_to_be_read_is_freed() {
    let dir = common::scratch("taken-to-read");
    let want = "aob\none\nnone\nbbb\n";
    prints(
        &dir.join("s.vyrn"),
        TAKEN_TO_READ,
        "a field taken to be read",
        want,
    );
}
