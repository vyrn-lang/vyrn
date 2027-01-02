# The Vyrn language

This is the reference for writing Vyrn. It states each rule once, with a short example where one helps, and says in one line what the compiler refuses and why. The standard library is in [std.md](std.md), ownership and release in [memory.md](memory.md), the `vyrn` commands in [tooling.md](tooling.md), and every rule it refuses by in [refusals.md](refusals.md).

## A program is a file

A program is a `.vyrn` file with a `main` that returns the exit code. `print`, which a program imports from `std/io`, writes one line to standard output.

```vyrn
import { print } from "std/io"

fn main() -> Int64 {
    print("hello, world")
    return 0
}
```

`main` must be `fn main() -> Int64`. A single file needs no project and no import: `vyrn run file.vyrn` compiles it to WebAssembly and runs it, and `vyrn build` makes a native binary from the same module.

## Lexical rules

- A statement ends at the end of its line. `;` is an optional separator, so `let x = 1; let y = 2` is two statements.
- `//` starts a comment. `///` is a documentation comment on the declaration that follows, or on a field of its outermost record; `vyrn doc`, editor hover, `jsonSchema` and `@cli` help read it. There are no block comments.
- Names are lowerCamelCase for values and functions, UpperCamelCase for types and variants.
- Keywords: `fn let mut if else while for in drop protocol import export impl self return true false type where match region break continue`. The words `gen`, `extern`, `test`, `bench`, `contract`, `read`, `modify`, `consume`, `await`, `fork`, `lazy`, `parallel` and `as` are keywords only where the grammar expects them.

Literals:

| Form | Type | Notes |
|---|---|---|
| `42`, `0x2a`, `0b10_1010` | `Int64` | Adapts to a sized integer sibling: `x + 5` with `x: Int32`. |
| `2.5` | `Float64` | Adapts to a `Float32` sibling. Decimal only; `1.5e-9` and `1e9` are floats too. |
| `'a'`, `'\n'`, `'\x7f'` | `UInt8` | A byte. Escapes: `\n \t \r \' \\ \0 \xNN`. |
| `true`, `false` | `Bool` | |
| `"text \{expr}"` | `String` | Escapes: `\n \t \r \\ \" \u{HEX}`. A raw newline is text. |
| `"""a "quoted" word"""` | `String` | A lone `"` or `""` is text. |
| `[1, 2, 3]` | `Array<Int64, 3>` | Becomes `Array<T>` where the context wants one. |
| `[:]`, `["a": 1]` | `Map<K, V>` | The context gives the value type. |

One `_` may stand between two digits of any number, as in `1_000_000`. The prefixes `0x` and `0b` are lower case, and hex digits are either case. A literal wider than 64 bits is refused. `\u{0}` writes a NUL, which a string holds like any other character.

## Declarations

A file holds these top-level forms, in any order:

| Form | Purpose |
|---|---|
| `import ...` | Takes names from another module. |
| `fn`, `gen fn`, `mut fn`, `extern fn`, `export extern fn`, `intrinsic fn` | Functions. |
| `type` | A record, a union, a refinement type or an alias. |
| `intrinsic type` | A type the compiler supplies, declared in its home (std only). |
| `intrinsic theorem` | A statement the logic takes with no proof, an axiom (std only). |
| `protocol`, `impl` | Named method sets and their implementations. |
| `contract` | The exports a module may have, read by generators. |
| `let`, `let mut` | Module state. |
| `export setting` | A constant that a build may give another value. |
| `test "name" { .. }`, `bench "name" { .. }` | Tests and benchmarks. |

`export` before a `fn`, `type`, `protocol`, `contract` or `theorem` makes it visible to importers. Declaration order does not matter, except that a module-state initializer may read only earlier state.

### Build settings

`export setting lowest: Level = Trace` declares a constant of its module whose value a build may change, by `--set std/log.lowest=Warn` or in `vyrn.von` (tooling.md).

- The type is `Bool`, an integer type, or a union of types with no fields. The default is a literal or the name of a member.
- Only its own module reads it, as module state. An import of it is refused: export a function that returns it. `setting` is a name everywhere else.
- A value the type does not hold, and a setting or a module that does not exist, are errors before the program is checked.
- An `if` whose condition is a constant keeps only the branch it takes. A condition is a constant where it is built from literals, module `let`s with constant initializers, settings, comparisons, `&&`, `||`, `!`, `match` and calls of functions with no type parameter whose body is one `return` of the same. Both branches are checked all the same.
- A call of a function whose body is empty after that is left out, with the values made only for its arguments. A value whose making calls anything that writes, reads state, waits or can stop the program is still made.

### Annotations

An annotation is data a generator reads off a declaration. It is `@Name { field: value }` before a `type` declaration, a field of its outermost record, a function or a parameter of a function, after the doc comment and before `export`. `@Name` alone is `@Name {}`.

```vyrn
import { Opt } from "./flags"

/// Serve a directory over HTTP.
export type Serve = {
    @Opt { short: "p" }
    port: Int64,
    verbose: Bool,
}
```

```vyrn
import { Query, Route } from "./routes"

@Route { path: "/users", method: "GET" }
export fn findUsers(@Query { name: "q" } text: String) -> Array<String> {
    return []
}
```

- `Name` is an imported record type whose fields have a JSON form ([Input and output](#input-and-output)), or `ns.Name` through a namespace import. Every field of the literal is a constant: a literal, or an option, a variant, an array, a map or a record of constants. A constant a refinement type rejects is refused where it is written.
- An annotation never changes the declaration it sits on, and no judgment of the program reads it.
- Reflection carries it: `TypeInfo.annotations` and `FnInfo.annotations` list each one as an `AnnotationInfo`, with its declaration's written name and the import specifier of that declaration's module, the field, variant or parameter it sits on (`""` for the declaration), its value as JSON and the `Origin` of its `@`. A generator gets the record back typed: `fromJson<Route>(a.value)`.
- It needs a reader, because a mark nothing reads does nothing. The module that declares `Name` reads it in one of two ways: a generator annotation of that module sits on the same type, or the module exports a `gen fn` and reflects a module with `moduleInterface` or `moduleCode`. A reflection lists a module's exports, so the second way reads no annotation on a private declaration. Any other annotation is refused. An annotation on a `gen fn` whose first parameter is a type of the module that declares `Name` needs no such reader, because the editor reads it: `@Machine { name: "GPU" }` of `std/generator/checked-code` names what a translator writes for ([Where a function runs](tooling.md#where-a-function-runs)).
- An annotation on a protocol, an impl, a method, a theorem, a `bench` block, a statement or a field of an anonymous record is refused. On a `test` block it is a mark, which `vyrn test` reads ([Tests and benchmarks](#tests-and-benchmarks)).

An annotation whose name is an imported `gen fn g(t: TypeCode, iface: ModuleInterface, ..)` is a generator. It sits on a `type` declaration, takes constants for the parameters after the second, and runs once while its module loads:

```vyrn
import { describe } from "./describe"
import { print } from "std/io"

@describe("pt")
type Point = { x: Int64, y: Int64 }

fn main() -> Int64 {
    print(describePoint(Point { x: 1, y: 2 }))
    return 0
}
```

- `t` is the declaration as written, its annotations included, and `iface.types` holds every type its shape names, transitively, as the module and its imports declare them. A generator reads its own module as written and each imported module whole.
- What it writes joins the declaration's module: that module's code and its importers see the names as the module's own, and the output sees the module's names and its imports. Everything it writes takes the declaration's visibility, so `@describe export type Point` exports `describePoint`.
- The output writes no `export`, no annotation and no name its module or another annotation of it declares; each is refused at the annotation. So a module generates in one round, after its imports.
- A generator reads data annotations through `t.info.annotations`, by name and module.

What Rust writes as an attribute, Vyrn writes as the construct that does the work, and an annotation is only data:

| Rust | Vyrn |
|---|---|
| `#[derive(PartialEq, Hash)]` | Nothing: a type whose fields have `Eq` and `Hashable` has them too ([Implied impls](#implied-impls)) |
| `#[derive(Serialize, Deserialize)]` | Nothing: `toJson(x)` and `fromJson<T>(s)` read the type |
| `#[derive(Parser)]` of clap, any derive macro | A generator annotation, such as `@cli` |
| `#[get("/users")]`, any helper attribute | A data annotation, such as `@Route { .. }` |
| `#[test]`, `#[bench]` | `test "name" { .. }`, `bench "name" { .. }` |
| `#[must_use]` | `impl MustUse for T {}`; an unread failure is refused without it |
| `#[no_mangle] pub extern "C" fn` | `export extern fn` |
| `#[doc = ".."]` | `///` |
| `#[inline]`, `#[allow(..)]`, `#[cfg(..)]`, `#[deprecated]` | None |

## Bindings

`let` binds a value once. `let mut` allows assignment. The type is inferred from the initializer, or written.

```vyrn
let name = "Ada"
let mut count: Int64 = 0
count = count + 1
```

- Assigning to a binding declared without `mut` is refused.
- An inner binding shadows an outer one of the same name: a `let`, a `for` variable, a pattern binder and a lambda parameter each start a new binding.
- A binding also shadows a function of its name in a bare call: `f(x)` calls the local `f` when it has a `fn` type, and is refused when it has another type. A dot call `x.f()` calls a local `f` of `fn` type.
- A binding that holds heap data moves on assignment. `let b = a` makes `a` unusable when `a` owns a `String`, an array, a map or a record that holds one. Write `a.copy()` when both need a value. A value with no heap, such as an `Int64` or a record of numbers, copies.

## Types

### Numbers

Every number type states its width. There is no unsized `Int`.

| Type | Values |
|---|---|
| `Int8`, `Int16`, `Int32`, `Int64` | Signed two's complement. |
| `UInt8`, `UInt16`, `UInt32`, `UInt64` | Unsigned. |
| `Int<N>`, `UInt<N>` | The integer of `N` bits, where `N` is 8, 16, 32 or 64. `Int<64>` is `Int64`: one type with two spellings, and every message says `Int64`. |
| `Float32`, `Float64` | IEEE-754. `Float32` rounds to single precision at every step. |
| `Bool` | `true`, `false`. |

A function takes an integer of any size with the size as its parameter (`examples/intsizes.vyrn`):

```vyrn
fn highBit<N: UInt32>(x: UInt<N>) -> Bool {
    return x >> UInt<N>(N - 1) == 1
}
```

`UInt<N>(x)` converts as `UInt8(x)` does. An `impl` for `UInt<N>` serves all four unsigned types. A literal of the type `UInt<N>` must fit 8 bits, the smallest size; `UInt<N>(300)` keeps the low bits.

- Integer arithmetic wraps at the type's width, `Int64` included: `Int64` max plus one is `Int64` min.
- A literal must fit its type, its sign included: `let x: Int8 = -128` is accepted, and `let b: UInt8 = -1` is refused.
- Division by zero traps. `%` is the truncated remainder with the sign of the dividend, so `a == (a / b) * b + a % b`.
- The parts of an expression run in written order: operands, arguments, fields, elements, entries and indices. `m + inc(m)`, where `inc` changes `m`, adds the `m` from before the call. If the part owns memory, as a `String` does, the change is refused unless the part is a `.copy()` ([memory.md](memory.md)).
- Operands of `+ - * / %`, comparisons and bitwise operators share one type. Nothing widens by itself: `Int32 + Int64` is refused.
- A conversion is a call named after the target type, or after an alias of it: `Int64(x)` widens or sign-extends, `UInt8(300)` wraps to `44`, `Int64(2.9)` truncates to `2`, `Float64(n)` converts.
- Bitwise operators are `& | ^ ~ << >>` on integers. `>>` is arithmetic on a signed operand and logical on an unsigned one. `~` stays within the width. A shift amount outside `0` to width minus one traps, and a constant one is refused.
- `x.clz()`, `x.ctz()` and `x.popcount()` count leading zeros, trailing zeros and set bits of an integer of any size, at the operand's type. Each is one wasm instruction at 32 and 64 bits, and two to four at 8 and 16. On zero, `clz` and `ctz` answer the width.
- `x.sqrt()` is the correctly rounded square root of a `Float64` or `Float32`, one wasm instruction. [std/math](std.md#numbers) holds the other float functions.
- `std/numbers`'s `float32Bits(x)` and `float64Bits(x)` give a float's IEEE-754 bits as the `UInt32` or `UInt64` of its width, and `float32FromBits(b)` and `float64FromBits(b)` read them back. Each is one wasm instruction and keeps every bit: a NaN's sign and payload, `-0.0` and the subnormals. `Float64(x)` of a `Float32` NaN gives a NaN whose payload is the engine's.
- `print` and interpolation write the shortest text that reads back as the same float of its width: `0.1 + 0.2` prints `0.30000000000000004`, `1.0` prints `1.0`. From 10^16 up and below 10^-4 the text has an exponent, `1.0e-9`. `std/numbers`'s `toFixed(x, 2)` writes a chosen number of decimals.

Operator precedence, loosest first: `||`, `&&`, `== != =~`, `< <= > >=`, `??`, `|`, `^`, `&`, `<< >>`, `+ -`, `* / %`, then unary `- ! ~`. Bitwise binds tighter than comparison, so `flags & mask == mask` is `(flags & mask) == mask`. `??` is right-associative.

`total += x` is `total = total + x`, and so are `-=`, `*=`, `/=`, `%=`, `&=`, `|=`, `^=`, `<<=` and `>>=`. The left side is any place an assignment takes: a name, a field or an element, and the calls in its indexes run once, before the right side, so `xs[next()] += 1` calls `next` once. The right side is one operand: `n *= a + b` is `n = n * (a + b)`. A type with `impl Add` has `+=`, and [`AddAssign`](#generics-and-protocols) runs it in place on a name. It is a statement with no value, so `let y = x += 1` is refused (`examples/compound.vyrn`).

### Strings

A `String` is UTF-8 bytes.

- `s.byteLength` is the length in bytes, read in constant time. `s.charCount()` walks the string and counts Unicode scalar values.
- `s[i]` is the byte at offset `i`, a `UInt8`. `bytes(s)` is the whole `Array<UInt8>`. `std/text`'s `stringFromBytes(b)` answers `Result<String, String>` and refuses invalid UTF-8.
- `+` concatenates. `==`, `!=`, `<` and the other comparisons compare bytes.
- `s =~ "pattern"` is a whole-string regular-expression match against a string literal, compiled at build time to one exact DFA. The literal is an island of `std/regex.syntax`: the editor colours it with that grammar, and a refusal stands at its place inside the literal. Lookahead `(?=..)` `(?!..)` and lookbehind `(?<=..)` `(?<!..)` nest to any depth; `^` and `$` are the string's ends, or a line's under `(?m)`; `\A`, `\z` and `\Z` are the string's ends; `\b`, `\B`, `\<`, `\>` and the `\b{..}` forms are ASCII word boundaries. A repeat after an assertion and a capturing group inside a lookaround are refused. A pattern with a backreference, an atomic group `(?>..)` or a possessive repeat has no DFA: `=~` runs `std/regex`'s backtracking search at run time, which the build links for it and which traps past its step budget, and a refinement type over such a pattern is never proved, so a constant keeps its run-time check. [std/regex](std.md#text) searches, counts and replaces.
- `x.toString()` renders a number, a `Bool`, a `String` or a type with `impl Show`.

Offsets in every string function are byte offsets. The `impl String` block of [std/strings](std.md#text) holds every String operation: split, join, slice, trim, case, search and padding.

### Interpolation and templates

`\{expr}` inside a string literal inserts the rendered value. `{` and `}` on their own are ordinary characters.

```vyrn
import { print } from "std/io"

print("\{w} by \{h} is \{w * h}")
```

A value renders if it is a number, a `Bool`, a `String`, or its type has an `impl Show`, written or [implied](#implied-impls): `print(p)` writes `Point { x: 1, y: 2 }`, and an array writes `[1, 2]`. Anything else is refused, with a hint to add the impl.

A name before a string literal is a tagged template. `tag"a \{x} b"` calls `tag(["a ", " b"], [x])`: the literal parts arrive as `Array<String>` and the holes as `Array<Value>`, where `Value = IntVal | StrVal | BoolVal`, each a record of one `value`. A hole takes what `print` takes: an integer that fits an `Int64` is an `IntVal`, and a value that is no integer, `String` or `Bool` is the `StrVal` of its text, so `\{1.5}` arrives as `"1.5"` and a `UInt64` as its digits. A literal with no hole gives one part and no value. A hole is always data and never structure, which is how a `sql` tag builds a parameterized query that no input can inject into.

A tag may take its holes as a type of its own. Where its second parameter is an `Array<T>` and the module of `T` declares `hole` in `impl T`, each hole is `T.hole(x)`, so its signature says what a hole holds. `std/database/sql` takes every type that implements `ToSql`:

```vyrn
impl Query {
    fn hole<T: ToSql>(x: T) -> Query {
        return x.toSql()
    }
}
export fn sql(parts: Array<String>, holes: consume Array<Query>) -> Query { .. }
```

`template"..."` builds the `Template` record `{ parts: Array<String>, values: Array<Value> }` without calling anything. `vyrn"..."` is a code quote; see [Generators](#generators).

### Arrays

| Type | Storage |
|---|---|
| `Array<T>` | Growable, on the heap. |
| `Array<T, N>` | Fixed length `N`, inline. `[]` is an `Array<T, 0>` where one is expected. |
| `BoundedArray<T, N>` | Up to `N` elements in the value itself, with a length and no heap. It has the interface of `Array<T>` for `push`, `pop`, `swapRemove`, `replace`, `[i]` and `for`; a `push` past `N` elements stops the program. A local whose elements pass the frame limit, `trap::FRAME_LIMIT`, is refused (`InlineTooLarge`). `SmallArray<T, N>` of `std/collections/small-array` starts in one and moves its elements to the heap past `N`. |

- An array literal is the array its place expects. `let xs = [1, 2]` states no type, so the uses of `xs` in the body decide: it is an `Array<Int64>` where one needs a growable array, as `xs.push(3)`, `sum(xs)` for a parameter `Array<Int64>`, `return xs` and `xs = [1, 2, 3]` and `xs.map(f)` do, and an inline `Array<Int64, 2>`, with no allocation, where none does. `let mut out = []` takes its element from the first such use, `out.push(1)`, and is refused where none fixes one. The elements keep their own type: a use that needs an `Array<UInt8>` is refused, so annotate the `let`. Rows of several lengths, `[[1, 2], [3]]`, are growable (`examples/growable.vyrn`). Where a type with a `FromItems` or a `FromArray` impl is expected, the literal builds that type: `let s: Set<Int64> = [1, 2]`, `let up: Vec3 = [0.0, 1.0, 0.0]` (`examples/arrayliterals.vyrn`).
- `xs[i]` reads and `xs[i] = v` writes in place on a `mut` binding. The index is checked, and an out-of-range index traps.
- `xs.length` is the element count.
- `xs.push(v)` appends. `xs.pop()` answers `Option<T>`. `xs.swapRemove(i)` removes element `i` and moves the last one into its place. `xs.replace(i, v)` stores `v` at element `i` and answers the element it displaced, which the caller owns; an out-of-range `i` traps as `xs[i]` does.
- `xs.reserve(n)` makes room for `n` more elements. `xs.append(ys)` consumes `ys` and moves its elements onto `xs`, so `ys` is dead afterwards; `xs.append(ys.copy())` keeps it, and `xs.append(xs)` is refused. `xs.copyFrom(ys)` releases the elements of `xs` and fills its buffer with copies of the elements of `ys`, so an element type `ys.copy()` refuses is refused. `xs.clear()` releases every element and keeps the buffer. Each works for every element type. `small.toArray()` copies a `SmallArray` out.
- `for x in xs { .. }` visits each element. `for x in consume xs` takes each element as an owned value and leaves `xs` dead after the loop. Both hold for `Array<T>`, `Array<T, N>` and `SmallArray<T, N>`. A consuming loop that ends early releases the elements it did not reach.
- `push` on a fixed `Array<T, N>` is refused, because its length is part of its type. `std/arrays/fixed`'s `concat(a, b)` consumes two and answers an `Array<T, N + M>`, and `append(a, x)` an `Array<T, N + 1>`.

A nested store writes through a field or an element: `r.a.b = v`, `xs[i] = v`, `xs[i].f = v` and `t.xs[k] = v` are legal, to any depth: `xs[i].f.g = v` and `xs[i].f.push(v)` too. An index runs once, also where the statement reads the place it stores to: `xs[next()].push(v)` and `xs[next()] += 1` call `next` once. The index runs first, then the argument, and then the push takes the array out of its place, so `ys[i].push(ys[0][0].copy())` reads the table it changes (`examples/pushorder.vyrn`). A user container's `atSet` answers its step wherever the step sits: `h.bag[0] = v`, `bs[0][0].f = v`.

### Map

`Map<K, V>` keeps insertion order.

```vyrn
let mut scores: Map<String, Int64> = [:]
scores["ada"] = 5
scores["ada"] = 6          // an update keeps the key's slot
let ada = scores["ada"]    // Option<Int64>
```

- A key is a `String`, an integer of any size, a `Bool`, or a type of your own that implements `Hashable`. A float is no key.
- `m[k]` answers `Option<V>`, which reads the value in place, and so does `m[k] ?? []`: `(m[k] ?? []).length` copies nothing. `m[k].copy() ?? []` is a value of its own. `m[k] = v` inserts or updates. A remove and a later insert move the key to the end.
- A map literal that writes one constant key twice is refused, because the map would lose the first value.
- `m.getOrInsert(k, d)` gives the entry of `k` to change where it lies, after one search, and adds the key with `d` if it is missing: `counts.getOrInsert(word, 0) += 1`, `groups.getOrInsert(key, []).push(v)`, `stations.getOrInsert(name, Station { sum: 0, count: 0 }).count += 1`, or as the argument of a `modify` parameter. The map copies a key it adds, so `k` is only read. `d` is an argument like any other: a call in it runs each time. The value written may not change the map, because the entry could be gone then. `m[k].push(v)` and `n[k] += 1` are refused, because the key may be missing, and so is a change of `m[k] ?? d`, which is a value.
- `m.has(k)`, `m.remove(k)` (answers whether a key was removed), `m.keys()` (an `Array<K>` in order) and `m.length`.
- `type Key<m: Contains> = m.Key where m.has(value)` is a key `m` holds, with no run-time check, for a `Map` and for any type that implements `Contains`; `std/map/known-keys` declares it (`import { Key } from "std/map/known-keys"`), and a program may declare its own: a branch on `m.has(k)`, an insert `m[k] = v`, a map literal that writes `k` and a parameter of the type prove it, and `m.remove(k)` drops it. A remove keeps a key that is another literal, or a name whose one `let` binds another literal: `Map.remove` states `!self.has(k)` and the frame over every other key (`examples/mapkeys.vyrn`). `m.get(k)` takes a `Key<m>` and hands back a copy of its value, with no `None` to handle; `m[k]` reads it in place as an `Option` (`compiler/vyrn-cli/tests/check/a_map_get_takes_a_key_the_map_holds.vyrn`).
- `for k in m` walks a snapshot of the keys in order, the array `m.keys()` hands back, so the body may store into `m`. The copy is made only if the body may change `m`. The map holds each of them while the body removes none, so `m.get(k)` in the loop needs no `Option`.
- `m.tally(k, n)` adds `n` to a count map in one probe. `m.tallyBytes(w, n)` keys a `Map<String, Int64>` by raw bytes and builds the `String` only on a miss.
- A key implements `Hashable`: a `String` or an `Int64` (`std/types/builtins`), a type parameter bounded by `Hashable`, or a user record or union with an `impl Hashable`, written or [implied](#implied-impls). The map hashes a record of scalars or a union of records with no fields by its bytes and never calls the impl. For a key that owns heap or a payload the map calls both impls: `hash` once per lookup or insert, `eq` on each entry with an equal hash.
- A float key is refused, because `NaN != NaN` and `+0.0 == -0.0` break key equality. Any other key type is refused by name.

On the wire a map is a JSON object. A key that is an integer or a `Bool` is the text it prints as, and no other text for it is read: `"07"` is an issue. A key of a refinement type keeps its rule. A map keyed by a record or a union of records has no JSON form.

### Records

A record type is a shape: named fields, in order.

```vyrn
type User = { name: String, age: Int64 }

let u = User { name: "Ada", age: 36 }
let mut next = u.copy()
next.age = next.age + 1
```

- Compatibility is by shape. A value with more fields fits where fewer are wanted, with no cast; two record types with the same fields are interchangeable. Width applies at the top of a value only: a record inside an array, an `Option`, `Result` or union's record, a `Map`, a function type or another record's field must have the same fields as the one expected. Copy explicitly, for example with `xs.map(..)`.
- A field may have the name of a keyword, as `type` of a JSON object does: `{ type: String }`, `Accessor { type: "VEC3" }`, `accessor.type` with the word on the line of its dot, and `Accessor { type: kind }` in a pattern. A keyword names nothing else, so a pattern gives such a field another name, and the `where` of the whole record cannot read it. The field's own `where` can, as `value`.
- A type argument counts even where no field mentions it: a `Handle<Order>` is no `Handle<Person>`, at the top of a value or inside one, as in `Array<Handle<Order>>`. Two arguments with the same fields are interchangeable, so the brand is the argument's shape. A record type with the same fields and no argument fits in either direction, which is how `Handle { .. }` builds a handle of any brand.
- A record is built by position too: `User("Ada", 36)` is `User { name: "Ada", age: 36 }`, and `Nil` alone builds `type Nil = {}`. A field whose type is one literal, as `kind` is in `type Circle = { kind: "circle", r: Int64 }`, has one value, so either form leaves it out: `Circle(2)`, `Circle { r: 2 }`. `User(name: "Ada", age: 36)` is refused: names go in braces. A variable of the type's name hides it.
- A field of a `mut` binding is assigned in place.
- A field may have a default, `type Page = { title: String, width: Int64 where value >= 1 = 100 }`. A literal that leaves the field out holds the default: `Page { title: "Home" }`. The default is a constant: a literal, a member with no fields, or an array, a map, a record or an operator of constants. It is checked where it is declared, and reads no variable and calls no function. A default may hold a record of its own type only where that record gives the field (`FieldDefaultEndless`). Only a literal with names takes it: `Page("Home", 100)` gives every value, `Omit` and the other derived records have no defaults, and `fromJson` still asks for the field. A generator reads a default as JSON in `TypeMember.default` (`examples/field-defaults.vyrn`).
- A record or a union may hold itself, `type Tree<T> = { v: T, kids: Array<Tree<T>> }`. One that holds itself at an argument that is more than its own parameter, as `Tree<(T, T)>` or `Row<N + 1>`, has no end and is refused where it is declared, because each type is written out before the program runs. `Swap<B, A>` inside `Swap<A, B>` ends.
- `Omit<T, f, ..>`, `Pick<T, f, ..>`, `Merge<A, B>` (B wins a conflict) and `Partial<T>` (every field an `Option`) derive record types at compile time.
- `==` and `!=` compare two records, two values of a union, two arrays or two maps by what they hold, through an `impl Eq` that is written or [implied](#implied-impls).

### Tuples

A tuple is a record whose fields are positions: `(Int64, String)` is the type, `(1, "one")` the value, and `t.0` its first part.

```vyrn
fn divmod(a: Int64, b: Int64) -> (Int64, Int64) where b != 0 {
    return (a / b, a % b)
}

let (q, r) = divmod(17, 5)
let squares = [1, 2, 3].map(n -> (n, n * n))
for (n, square) in squares { print("\{n} \{square}") }
```

- A tuple has two parts or more. `(a)` is `a` in parentheses, in a type, a value and a pattern alike, and `()` is refused: `Unit` is the type with nothing in it.
- A tuple is built, stored, copied and freed as a record is. A part of a `mut` binding is assigned in place, `t.0 = 5`, and `t.1.0` reads a part of a part.
- A tuple fits only a tuple with the same number of parts, each fitting the one in its place: width drops a named field that nothing asks for, and `(1, 2, 3)` is refused for `(Int64, Int64)`.
- `type Pair = (Int64, String)` names one. `(1, "one")` and `Pair(1, "one")` both build it, and a union may list `Pair`.
- The parts have no names, so a tuple takes no `where` rule and no `Merge`, and it has no JSON form. Where a reader needs names, write a record.
- A tuple compares, prints as `(1, one)` and keys a `Map` where its parts do ([Implied impls](#implied-impls)): `grid[(x, y)] = 1`. It takes no written impl: name it, `type Pair = (Int64, String)`, and implement the protocol for `Pair`.
- Patterns take a tuple apart: see [Pattern matching](#pattern-matching).

### Unions of records

`A | B` over declared record types is a value of one of them, and the record's name tells which. The union creates no name: each member is a type declared on its own, so a misspelled one is an unknown type.

```vyrn
type Debug = {}
type Info = {}
type Warn = {}
type Level = Debug | Info | Warn
```

```vyrn
type Circle = { kind: "circle", r: Int64 }
type Square = { kind: "square", side: Int64 }
type Shape = Circle | Square

type Nil = {}
type Cons<T> = { head: T, tail: List<T> }
type List<T> = Nil | Cons<T>

fn area(s: Shape) -> Int64 {
    return match s {
        Circle(r) => 3 * r * r,
        Square(side) => side * side,
    }
}
```

- A value of a member is a value of the union, with nothing written: `area(Circle(2))`, `let s: Shape = Square(3)`. It fits by its name, so a record with the same fields under another name does not. A union fits a larger one that has each of its members.
- A pattern names the member and binds its fields in order, leaving out a field whose type is one literal, `Circle(r)`, or names the fields it reads, `Circle { r }`. A `match` covers every member.
- Branches of an `if`, arms of a `match` and elements of an array join to the union a declaration names: `if ok { Cons(1, Nil) } else { Nil }` is a `List<Int64>`. Two records no declaration joins are refused there, unless the type is written.
- A union is the set of its members: the order they are written in matters to a derived member alone, which counts them in it, and a union inside a union gives its own. Two members with one name, as in `Some<Int64> | Some<String>`, are refused, and so is a bare type parameter.
- A record without its own method answers with the one union that lists it: `Circle(2).area()` calls the `area` of `impl Shape`. Two unions that both have the member leave the call refused, and so does a method that takes `modify self`, because it could write another member into the record's place.
- A member is never read as another by its fields: with `let mut l = Debug`, a later `l = Info` is refused, and `let mut l: Level = Debug` takes both. Outside a union two records fit by shape. The union that counts is one declared in the module of either record or in the module that uses them.
- `type Locale = En`, with `En` a record, is the union of that one member, so a list of cases may start with one.
- `impl Run for Device {}` with no members gives the union `Device = Gpu | Cpu` each member type's own: a call matches on the value and calls the `run` of the record it holds (`examples/unionimpls.vyrn`). It is refused where a member type has no impl of the protocol, and where the protocol fixes an associated type or constant, states a `where` clause about `self`, declares a projection or a member without `self`, or names `Self` other than as the receiver or the whole result. The records' private fields stay private: no module that calls a given member needs them. A member that only reads or modifies `self` is given for records whose fields own no memory and that have no `impl Owned`, because the call would copy them and release the copy. A protocol that derives its members, such as `Eq`, derives them for the union as before.
- A record in a union keeps its own release: a union that holds a `Socket` closes it ([Memory](memory.md)).
- A union takes impls, derived ones too, and may be recursive and generic. `Array<Circle>` is no `Array<Shape>`, because the elements are stored differently.
- Crossing into a union moves the record's fields beside a tag, so a value that is only read is refused where it would be kept, as in any other move: write `.copy()`. A `read` parameter takes it as it is.

### Values of any type behind a protocol

`any P` is a value of any type with an `impl P`. No declaration lists the types, so a list holds values of types from several modules, and a library takes a type its users write later.

```vyrn
protocol Area {
    fn area(self) -> Int64
}

type Circle = { r: Int64 }
type Square = { side: Int64 }

impl Area for Circle {
    fn area(self) -> Int64 { return 3 * self.r * self.r }
}

impl Area for Square {
    fn area(self) -> Int64 { return self.side * self.side }
}

fn total(shapes: Array<any Area>) -> Int64 {
    let mut sum = 0
    for s in shapes {
        sum += s.area()
    }
    return sum
}

fn main() -> Int64 {
    return total([Circle { r: 1 }, Square { side: 2 }])
}
```

- A value enters `any P` where that type is expected, with nothing written: an argument, a `let` with the type, a field, an element, a return. It moves in, as into a union.
- It has the members of `P` and of each protocol `P` requires, and it satisfies the bound: `fn f<T: P>(x: T)` takes one. An `any P` enters `any Q` where `P` requires `Q`.
- A call runs the member of the type the value holds. It reads, modifies or consumes `self` as `P` says.
- The compiler builds it as a union of the types that enter it in the program (`vyrn-frontend/src/any.rs`), so there is no pointer to a function, and a program that writes no `any` pays nothing. A call costs one `match`. An `Int64` or a `String` lies in place, and a record is put in a heap block of its own when it enters (unless it is two `Int64`s), which a union of records does not need.
- `any P` or a union: write a union where you know every type, because `match`, a derived `==` and JSON need the whole list. Write `any P` where you do not.

Limits:

- `==` and `!=` are refused, because two values may hold different types. Compare what `P` answers, `a.area() == b.area()`, or write `impl Eq for any Area`. The same holds for `print` and `impl Show for any Area`, unless `P` requires `Show`.
- `match` cannot ask which type a value holds, and nothing turns it back into that type. Add a member to `P` that answers what the arms would do.
- It has no JSON form: `toJson` and `fromJson` refuse it and each type that holds one.
- A value enters by itself and not inside another: an `Array<Circle>` is no `Array<any Area>`. Build the array with a loop that pushes each.
- A value whose type is a type parameter does not enter: `fn f<T: Area>(x: T)` cannot store `x` as an `any Area`. Take `any Area` there.
- `any P` is no case of a union.
- A protocol cannot be used where a call would need to know the type: one with an associated type or constant, a projection, a `where` clause, a member with no `self`, or `Self` other than as the receiver or the whole result. So there is no `any Eq`. The refusal names the member.
- A member that takes `modify self` and waits is refused for a type that enters, because a cancelled wait would leave the value empty. Take `self` or `consume self` and answer what changes.
- A call may wait where a member of one entering type does, so it is marked `await` as a call through a function value is ([Tasks](#waiting)), and the mark is never refused.

### Option and Result

There is no null and no exception. `Option<T>` is `Some(T)` or `None`. `Result<T, E>` is `Ok(T)` or `Err(E)`. Both are ordinary unions of records, `None | Some<T>` and `Err<E> | Ok<T>`, declared in `std/option` and `std/result`, that every program can name without an import. See [Failure](#failure) for `?`, `??` and `panic`.

### Refinement types

A refinement type is a base type and a predicate over `value`, the value being checked, written after `where`. The compiler proves the predicate where the facts allow it, and checks it at each boundary where they do not.

```vyrn
/// The port to listen on.
type Port = Int64 where 1 <= value <= 65535
type Slug = String where value =~ "[a-z]+(-[a-z]+)*"
type User = {
    name: String where value.byteLength >= 3,
    age: Int64 where adult: value >= 18 where value < 150,
}
```

- A predicate uses comparisons, `&&`, `||`, arithmetic, `value.byteLength` and `=~`, and a call of a function of the same module that takes the predicate's binds, returns `Bool` and is comptime-pure. A constant entering a type whose rule calls keeps its run-time check. On a record, a trailing `where` states a rule across fields, and a `where` on a field constrains that field.
- A `where` may repeat, and all of them hold. `where adult: value >= 18` names a rule, so the trap of a failure says ``validation failed for `User.age`: `adult` `` and a list of problems has the id `User.age.adult`. A rule cannot have the name of another rule of its type, or of a field beside it. This holds in every place that takes a `where`: a type, a field, a parameter, a result, a `let` and a loop. The `where`s of one result have one guard: `where K: LawfulHash => ..` on each of them, or on none.
- Comparisons chain: `a < b <= c` is `a < b && b <= c` with `b` evaluated once, in every expression. A chain points one way, `<` with `<=` or `>` with `>=`.
- `Port(n)` constructs. A constant that satisfies the rule is proven at compile time and costs nothing; a constant that breaks it is refused; a runtime value that breaks it traps. The compiler drops the check where the facts before it prove the rule, and a value of an integer refinement type gives the compiler its rule's comparisons as facts: with `i: Idx` and `type Idx = Int64 where value >= 0 && value < 8`, `xs[i]` on an `Array<Int64, 8>` runs no index check.
- `Port?(n)` answers `Option<Port>`: `None` when the rule fails. Use it for input the program does not control.
- Every boundary checks the rule without a call: a `let` annotation, an assignment, an argument, a return, a record field, an array element and a map insert.
- A parameter may state a rule over its argument and the arguments before it: `fn at(b: Array<Int64>, i: Int64 where value >= 0 && value < b.length)`. A comparison's side is a sum of terms, each an integer literal, or `value` or an earlier `read` or `modify` parameter: the integer itself, its `.length`, `.byteLength` or integer field, or the `.length` of its field, times a literal factor. `.length` reads any type that implements `Length`: an array or a `Map` its header, and a user type the part its member's result clause names, so after `fn length(self) -> Int64 where value == self.data.length` a clause's `w.length` is `w.data.length`. A user type whose member states no such clause has no `.length` in a clause. So `i: Int64 where value >= 0 && value + 1 < b.length` bounds `b[i + 1]`, `skip: Array<UInt32> where value.length >= 256` states the parameter's own length, and `t: Tensor where value.shape.length >= 1` the length of its field `shape`. A constant parameter of the function is a number there, and so is arithmetic over it: `fn at<N: UInt32>(b: Array<UInt8>, i: Int64 where value >= 0 && value + N / 8 <= b.length)` asks for 4 bytes where `N` is 32. A constant with no number there, as `8 / N` where `N` is 0, fails the check. A sum or a multiple is over `Int64`, and a product of two values is refused: ``a `where` clause multiplies `value` by `n`, and only a conjunct of a result clause or a loop invariant of a function with a `proof` block multiplies two values``. A clause states a fact of mathematical integers, so its check fails where a side leaves `Int64`. `&&` joins the comparisons, and only a `read` parameter carries a clause. Every call checks the clause and the body assumes it. Clauses that contradict each other, or the types of their parameters, are warned of: ``no call of `pick` passes its `where` clauses: `n > 5` and `n < 3` never hold together``. A clause over a `modify` parameter is a promise of the body: each write of that parameter proves it again while the clause's parameter is read later, or the program is refused, as after a `let`'s write. The compiler drops the check where the caller's facts prove it; otherwise a failure traps at the call with ``validation failed for parameter `i` of `at` ``.
- A function may state a rule over its result after the result type: `fn mid(lo: Int64, hi: Int64 where value > lo) -> Int64 where value >= lo && value < hi`. `value` is the result, and the clause may name every `read` or `modify` parameter, in the grammar of a parameter clause. A `modify` parameter is its value at the return, which is the argument's after the call, and `old(e)` is the value of `e` where the call starts: `fn add(xs: modify Array<Int64>, v: Int64) -> Unit where xs.length == old(xs.length) + 1`. `old` is a word in a result clause, and in a loop's rule where a call takes `old(xs)` of a `modify` parameter, as `decreases` is only after a loop's rules, and it takes a parameter or a part of one. Where the clause bounds a `modify` argument's length or value by its old one, the caller moves it by those bounds, so after `let n = xs.length` and `add(xs, 0)`, `xs[n]` runs no check. A result clause may join comparisons with `||` and negate them with `!`, as cases one of which holds, at most eight: `fn take(xs: modify Array<Int64>) -> Unit where xs.length == old(xs.length) - 1 || old(xs.length) == 0 && xs.length == 0`. A return's check passes where one case holds. A caller drops each case the facts at the call refute and assumes the one left, or moves the argument by the widest bounds the cases left state, so a loop `while xs.length > 0 decreases xs.length` around `take(xs)` ends. Each `return` checks it, as does the end of a body that falls off it, and every direct caller assumes it, its arguments in place of the parameters. The compiler drops a check the body's facts prove; otherwise a failure traps at the return with ``validation failed for the result of `mid` ``. In a module the manifest names in `proved`, a kept check whose clause a sampled call breaks, in a body of the fragment `vcgen` reads, is refused with the call, which the logic kernel confirms: ``the result clause of `countUp`, `value == 2 * n`, is false: `countUp(1)` returns 3``. A clause on `-> Unit` that names only parameters (`-> Unit where i >= 0 && i < n`) is a lemma: a call proves it for the caller. Write the clause on the signature's line: `vyrn fmt` indents a line by its open brackets alone, so a `where` that starts a line sits in column 0.
- A type declaration's lowerCamelCase parameter is a value of the type it is bounded by: `type Index<xs: Array<T>> = Int64 where value >= 0 && value < xs.length`, `type Sized<T, n: Int64> = Array<T> where value.length == n`. A name in that type that no declaration declares, `T` here, is fixed by the argument's type, and the base may name it: `type Key<m: Map<K, V>> = K where m.has(value)` is a key `m` holds, of `m`'s key type. A value parameter's kind may be a protocol, as a type parameter's bound is: `type Key<m: Contains> = m.Key where m.has(value)` takes a value of any type that implements `Contains`, and `m.Key` is the type its impl fixes `Key` to, the type its `has` takes. An argument of a type with no impl of the protocol is refused. On a `let` the compiler learns that type from the argument only in the check, so `let key: Key<rows> = k` binds `k`'s type, and the rule's call refuses a key of another type. The argument is a name: a `read` or, at a parameter, a `modify` parameter written before it, a field path of one, or its `.length`, as in `fn at<T>(xs: Array<T>, i: Index<xs>) -> T` and `fn doubled(a: Array<Int64>) -> Sized<Int64, a.length>`. A member's receiver is such a parameter: `fn slot(self, at: Key<self>) -> Int64` takes a key its receiver holds (`compiler/vyrn-cli/tests/check/a_member_takes_a_key_of_its_receiver.vyrn`). Such a value type is the whole type of a parameter, a result or a `let`. It is its base, and its rule, with the argument in place of the parameter, is that parameter's, the result's or the `let`'s clause: `i: Index<xs>` is `i: Int64 where value >= 0 && value < xs.length`. On a `let` the argument is a local name before it, and the clause is a promise every write of that name keeps. After `let ys = xs` the promise names `ys`, and after `consume xs` it is gone: `i` is an `Int64`. A record field's value type names another field: `type Cursor = { xs: Array<Int64>, at: Index<xs> }` has the rule `at >= 0 && at < xs.length`. Nothing checks that rule at run time: a literal and each group of field writes must prove it, or the program is refused, and only a literal of `Cursor` makes one, never a record of the same shape. A body assumes it of a `Cursor` parameter. So a call substitutes its arguments for the names, and where an argument is no name, as in `at(load(), 0)`, the call keeps the check. A result's `Option` of a value type over an integer base keeps the rule of the integer its `Some` holds: `fn find(xs: Array<Int64>, x: Int64) -> Option<Index<xs>>` returns `Option<Int64>`, every `Some` it returns must be proved in range, and the `Some` arm of a caller's `match` holds `i >= 0 && i < xs.length`, so `xs[i]` there has no check. Nothing checks that rule at run time, so a return the compiler cannot prove is refused. A construction writes each argument and is an expression: `Index<xs>(i)` is `i` as an `Index<xs>`, and traps with the type's sentence where the rule fails, and `Index<xs>?(i)` is an `Option<Index<xs>>`, `None` there. A value type whose value parameter's kind is a protocol has no constructor, because no signature names `m.Key`; a `let` of the type checks a value. A value type anywhere else, and a type argument that is no name or of another type, as `Index<3>`, are refused.
- A clause may state a fact of an array with an order predicate: a function with one type parameter bound by `Order`, one array parameter and a `Bool` result, such as `std/sorting`'s `sorted<O>(value)`, no element before the one ahead of it under the order `O`, and `strict<O>(value)`, each element before the next. An order is a type from `std/sorting`: `Asc<Person, age>` orders people by age, `Desc<O>` reverses `O`, and `Then<A, B>` breaks `A`'s ties by `B`. A type parameter bound by `Order` is an order too, so a generic function may write `Desc<O>` or `Then<A, B>` over its own parameters; each call's type arguments must make such an order join orders of one type, and a generic caller that hands its parameters on writes the order itself. A generic alias of an order is an order of its parameters: `type Lex<A, B> = Then<A, B>` makes `Lex<Asc<Person, age>, Asc<Person, name>>` an order. A fact is a conjunct of its clause, never under `||` or `!`, and has no run-time check: every call proves a parameter's fact and every return the result's, or the program is refused. The proof follows the flow and knows a predicate only by its laws: proved functions whose result clause has one of five shapes, read at the orders their type parameters stand for. `xs.length <= 1 ==> p<O>(xs)` with an empty body says a short array holds `p`; `p<O>(old(xs)) && !before<O>(v, old(xs)[old(xs.length) - 1]) ==> p<O>(xs)` over `xs.push(v)` (or `before<O>(last, v)`) says a push keeps it where the flow shows the value in order; `p<O>(old(xs)) ==> p<O>(xs)` over `xs.pop()` says a pop keeps it; `p<O>(xs) && 1 <= k && k < xs.length ==> !before<O>(xs[k], xs[k - 1])` says what it tells of neighbours; and `p<X>(xs) ==> q<Y>(xs)` passes one fact to another, as `std/sorting` passes `sorted<Then<A, B>>` to `sorted<A>`. `std/sorting` proves these laws of `sorted` and `strict` from their bodies, and a program's own predicate with the same laws gets the same facts. A branch on a call of the predicate holds the fact on its true side: `if sorted<ByAge>(ps) { .. }`. A test joined by `&&` holds each part's fact where it is true, and one joined by `||` the denial of each part where it is false, as after `if n > 9 || !sorted<ByAge>(ps) { return }`. A `Bool` name says the same later, until a write of `ps`: `let ok = n > 0 && sorted<ByAge>(ps)`. A function whose every return the flow shows holding a fact gives it, so `lowerBound<ByAge>(sort<ByAge>(ps), p)` is accepted, and `lowerBound` on an array no row shows sorted is refused with ``` `lowerBound` needs `sorted<Asc<Int64>>` of `xs`, and nothing shows it holds ```.
- A clause may call a declared function that takes `read` parameters, answers `Bool` and does no more than allocate and trap, as `small(value)` for `fn small(x: Int64) -> Bool`, or a builtin member that reads its receiver and answers `Bool`, `m.has(k)`, and may compare an element: `fn put(xs: modify Array<Int64>, v: Int64) -> Unit where xs[0] == v`. The integer prover decides neither, so each is an opaque atom: a conjunct of its clause, negated by `!` or not, never under `||`, and never checked at run time. Nothing runs the function, and the effect judgment's row for it decides the rule: ``a `where` clause calls `loud`, whose effects are `write-output` `` refuses a predicate that prints. Every call proves a parameter's atom, every return the result's, a `let`'s write its promise and a loop's head its invariant, or the program is refused with ``the call to `need` needs `small(value)`, and nothing shows it holds here``. An atom holds where a callee's result clause states it, its arguments in place of the parameters, where a parameter's clause states it at the body's entry, where a branch on a call of the function, or on its `!`, took that side, alone or as a part of `&&` or `||` as above, and, for `xs[i] == v`, after the store of `v` into `xs[i]`. After `m[k] = v`, `m.has(k)` holds, and so does every `has` atom of `m` that held before it: `Map`'s `atSet` in `std/types/builtins` states `self.has(k) && forall j: K, j != k ==> self.has(j) == old(self).has(j)`, a postulate no body proves. Any other write of a name the atom reads drops it, `m.remove(k)` included: an assignment, a store into a part, and a call that modifies or consumes the name. A result clause may also state `value == x` of a name `x` that is no integer or array, as `fn keep<T>(x: T) -> T where value == x`. It is an opaque atom, and a caller holds of the result every fact it holds of `x`; `return x.copy()` proves it.
- A result clause may state an implication `P ==> Q`, where `P` and `Q` are conjunctions of opaque atoms: `fn step(x: Int64) -> Int64 where small(x) ==> small(value)`. It is a conjunct of its clause, never under `||` or `!`, and no other clause or expression takes `==>`. A caller holds every atom of `Q` where every atom of `P` holds at the call, its arguments in place of the parameters. A return proves it where each atom of `Q` holds or is an atom of `P`, or is refused; nothing checks `==>` at run time. In a function with a `proof` block, `vcgen` proves it instead, from the bodies, and a plain atom of the clause too, so a function that sorts its parameter in place states `where sorted<Asc<Int64>>(xs) && perm(xs, old(xs))` (`examples/sortinplace.vyrn`): an atom that calls a function whose result clause states its value both ways by bounded quantifiers, or a relation such as `before<O>` over a name or an element, is read by that meaning, an atom over `old(..)` where the body starts and every other atom at each return, which may be a `Unit` body's end. `std/logic/permutations`'s `perm(xs, ys)` says that two lists hold the same values, each as many times. A clause may call a function to `Prop` like it on a `modify` parameter and its `old(..)`, and a loop's rule may too in a body with a `proof` block. The proof knows such a function by two theorems of its module, read by their statement: one that a list relates to itself, and one that a list with two elements traded relates to what it did before. So two stores that trade two elements keep the atom, and any other write ends it. Two limits: an element is one word, as an integer, a float or a `Bool` is, and not a String or a record; and the two theorems are in the same file or in std, because no check proves the theorems of another module. So a theorem about an array's order is a function whose body makes the one change: `fn snoc(xs: modify Array<Int64>, v: Int64) -> Unit where mySorted(old(xs)) && !before<Asc<Int64>>(v, old(xs)[old(xs.length) - 1]) ==> mySorted(xs) { xs.push(v) } proof { case result => omega }` is kernel-checked, and a twin without the premise on the last element is refused at `result` (`examples/snocsorted.vyrn`). `P` and `Q` may also compare integers, on both sides too, as `value.length > 0 ==> xs.length > 3`: each return shows such a clause by the `proof` block or is refused (`compiler/vyrn-cli/tests/check/a_proof_shows_an_implication_of_comparisons.vyrn`), and a caller holds `Q` where it shows `P`, at the call or in the branch of a later test, so after `let p = pair(xs)` a test `p.n >= 5` proves `xs[3]` of a clause `value.n >= 5 ==> xs.length > 3`. A write to a name `P` reads ends that. Where the result's type is a union (`Option<T>`, or a type of the program's own), `P` may be `value == C(y1, .., yn)` alone, for a variant `C` holding `n` values, where each `y` is a distinct name no parameter takes, and `Q` reads each `y` as the value `C` holds at its position; or `value == N` alone, for a variant without one. The caller holds `Q` on the `match` arm that binds that variant, a `_` arm included where it is left one variant, with each `y` read as the arm's binder at its position; a comparison of integers in `Q` over a variant that holds only integers is the integer prover's, for any union: after `fn take(..) -> Option<Int64> where value == None ==> xs.length == 0`, the `None` arm knows `xs` is empty. A return of a literal `C(v)` or `N` holds an implication under the other variant, and what holds of `v` where `C(v)` is made holds of `y`. A clause compares two arrays element for element with a bounded quantifier, of any element type: `all(k in 0..n, xs[from + k] == ys[k])`, with an offset `from` on one side at most, and `k != i ==>` before the comparison to leave slot `i` out; `xs` and `ys` are arrays or `old(..)` of one, and `n`, `from` and `i` integer sums that do not read `k`. Any other shape is refused with `` `all(..)` compares two arrays element for element, which a clause writes `all(k in 0..n, xs[from + k] == ys[k])` ``. The fact judgment reads such a comparison as an atom, so the result of `xs.push(v)`, `xs.append(ys)`, `xs.reserve(n)` and `xs.copyFrom(ys)` holds the comparisons its declaration in `std/arrays` states: `all(k in 0..xs.length, value[k] == xs[k])` and, for `append`, `all(k in 0..ys.length, value[xs.length + k] == ys[k])`. The compiler reads a builtin's shape (`prelude::ShapeMap`) from those clauses by their shape alone, and names no function of `std/option`. A type parameter no parameter or result type names is fixed by no call: `fn id<O: Order>(x: Int64) -> Int64 where mark<O>(x) ==> mark<O>(value)`. Inside the clause it ranges over each instance the caller's atoms name, so after `if mark<Asc<Int64>>(a)` the call `id(a)` holds `mark<Asc<Int64>>` of its result. The instance takes it at `Never`, so only a clause may name it: a body that does is refused with `` `O` is fixed by no parameter, so only a clause may name it ``.

```vyrn
fn step(x: Int64) -> Int64 where small(x) ==> small(value) {
    return x
}
```

- A part of a result clause that passes the function its own name is about the function and not about a value: `fn weigh(x: Float32, w: Float32) -> Float32 where Gpu<Float32>.runs(weigh)` promises that a GPU can run `weigh`. A member writes its type too, `where Gpu<Float32>.runs(Vec.twice)`. The compiler settles such a part while the program compiles, no return checks it, and a caller assumes nothing from it. It stands between the `&&` of the clause beside parts about the result, `where Gpu.runs(larger) && value >= 0`, may use `||` and `!` within itself, and names no parameter and no `value` (`compiler/vyrn-cli/tests/check/a_promise_about_a_function_names_no_value.vyrn`). The function may have `where` clauses and `modify` parameters, but no type parameters, because a generic function has a body for each type. What the called function answers has to follow from constants and from `translates(f, with)` of `std/generator/checked-code`, which is true if the translator `with` accepts `f`; any other answer is refused with ``the `where` clause of `f` hands on the function itself, and no constant decides it``. `Gpu.runs` and `Shader.runs` are such functions of std, and a library writes its own in the same way (`compiler/vyrn-cli/tests/check/a_library_asks_its_own_translator_of_a_function.vyrn`). A broken promise is refused at the function with the translator's reason: ``` `weigh` breaks its `where` clause: a device cannot run `weigh`: it calls `wide` at line 8, which has a result of `Float64`, which no kernel holds ```.
- A result clause of an `intrinsic` or `extern` function may state a frame, `forall j: K, j != k ==> f(s, j) == f(old(s), j)`, where `s` is a `modify` parameter, `k` a parameter and `f` a function of the opaque-atom grammar. It is a conjunct, never under `||` or `!`. A call keeps each atom `f(s, j)` the caller holds where `j` is a literal other than `k`, or where the clause states the atom at `k` with the same truth. A frame without the guard, `forall j: K, f(s, j) == f(old(s), j)`, keeps every key: a call keeps each atom `f(s, j)` the caller holds, whatever `j` is. A body may state that one, and the fact judgment shows it: each write of `s` is a call that keeps every key of it too, or one whose frame keeps each key but its own `k`, where the atom at `k` held before the call and its clause states it after with the same truth, as `m[k] = v` at a key `m` holds; any other write is refused (`compiler/vyrn-cli/tests/check/a_function_that_keeps_every_key_of_its_map.vyrn`). A body's guarded frame is refused, because the prover cannot show it and a `forall` is no run-time check. Any other `forall` is refused, but for the one below.
- A result clause may state what the result has at each key an argument has, `forall j: K, f(s, j) ==> g(value, j)`, where `s` is a parameter the function does not write and `f` and `g` are functions of the opaque-atom grammar: `Map.map` states `forall j: K, self.has(j) ==> value.has(j)`. A caller that holds `f(s, j)` holds `g` of the result at `j`. A body shows it at each `return` by a call whose clause states it, or by a `for` over every key that ends each turn with `g` of its key; a `break`, a turn that may leave a key out or a later write that may drop one is refused (`compiler/vyrn-cli/tests/check/a_loop_over_every_key_keeps_the_keys.vyrn`). A private function needs no such clause: its callers read what each of its returns shows, and `vyrn why --cost` and the editor print it on the function. So `stamp(redact(users), 7)` has each key of `users` (`examples/keptkeys.vyrn`). `Map.keys` states that every key is an element, `forall j: K, self.has(j) ==> any(i in 0..value.length, value[i] == j)`, a form only an `intrinsic` or `extern` function may state.
- A `let` with a type may state a clause in the same grammar over `value` and the local names before it: `let mut ys: Array<Person> where sorted<ByAge>(value) = sort<ByAge>(raw)`. It is a promise. Every write of the binding keeps it: the `let`'s value, an assignment, a store into a part, a `push` and a call that modifies it. A comparison is checked after each write unless the compiler proves it, and a failure traps with ``validation failed for the `where` clause of `i` ``. A fact is never checked, so a write that may break it is refused at the write: ``the push on line 8 may break the promise of `ys` on line 6, `sorted<ByAge>(value)` ``. `insertSorted` keeps the order. A comparison over another name, as `let i: Int64 where value < xs.length`, is proven after each write of that name while the binding is read later, and a write the compiler cannot prove it after is refused, because the check would sit on a value the write did not touch: `` `xs` may break the promise of `i` on line 6, which is read later ``. So `xs.push(v)` keeps it, `xs.pop()` is refused while `i` is read after it, and a `pop` after the last read of `i` is accepted.
- A `while` may state an invariant after its condition: `while j < xs.length where i < j { .. }`. It is a rule over the locals in scope at the loop, in the grammar of a `let` clause, and it holds at every head. The state before the loop must prove it, and so must the end of each turn and each `continue`; then each turn assumes it, so `xs[i]` above runs no check. Nothing checks it at run time, so a proof that fails is refused: ``the invariant of the loop on line 5, `i < j`, does not hold where the loop starts``, or ``may not hold after a turn that ends on line 9``, each with what it needs. Where the integer prover leaves an invariant unshown, `vcgen` tries the body in the logic: if every local is an integer of any width, a `Bool`, an array parameter of integers or `Bool`s or a record or a sum whose fields and payloads are `Int64` and `Bool`, `Option<Int64>` included, and the body uses `+ - *`, comparisons, `&&`, `||`, `!`, `if`, loops, `return`, an array's `length` and its element at a local or a literal index, it states the body's goals by weakest precondition, adds each parameter clause and each starting bound of a local as candidate invariants, closes each goal with a linear certificate, and the logic kernel checks the whole proof (`examples/countinv.vyrn`). A `proof` block after the body names the goals it closes: `} proof { case loop.keeps => omega }`. A goal's name is `loop.entry`, `loop.keeps` or `loop.ends` for the first loop (`loop2.keeps` for the second), `result`, `fits` for an operation's value within `Int64` and within its own type's width, which the model wraps at as the wasm does (`examples/narrowfits.vyrn`); every name and every element keeps its type's bounds, so a byte read lies in `0..=255` (`examples/bytesfit.vyrn`), `index` for an element read within its array (`examples/countbelow.vyrn`), and `promise` for a `let` clause; a case's tactics are tried in order and the first that closes the goal proves it, and a goal no case names is closed by `omega; bounds`. `omega` closes a linear goal from the linear premises; `ring` reads each side in its polynomial normal form, each monomial an atom, so `s == i * i` gives `s + 2 * i + 1 == (i + 1) * (i + 1)`; `bounds` also reads each product of two linear premises, so `0 <= a` and `a < 1000` keep `a * a` within `Int64` (`examples/squarefits.vyrn`). A conjunct of a result clause or a loop invariant of a function with a `proof` block may multiply two values, `-> Int64 where value == n * n`: nothing checks it at run time and the integer prover never reads it, so only the proof shows it (`examples/sumoddloop.vyrn`), and in a module the manifest proves a call that breaks it is refused with the call. Any other clause that multiplies two values is refused: ``a `where` clause multiplies `i` by `i`, and only a conjunct of a result clause or a loop invariant of a function with a `proof` block multiplies two values``. `bounds` in a theorem is refused: ``theorem `twice` is not proved: `bounds` closes the goals of a body's `proof` block``. A body with a `proof` block is proved by `vcgen` or refused: ``the proof of `countUp` does not hold: `omega; bounds` finds no polynomial proof of `fits`, at the goal `...` ``, and a case that names no goal of the body is refused with the body's goals (`examples/countcases.vyrn`). An invariant that names a binding of the loop body is refused, because the name has no value at the head. `while let` takes none.
- A loop invariant or a result clause may state a bounded quantifier as a conjunct: `all(k in a..b, P)` holds where `P` holds for each `Int64` `k` with `a <= k < b`, and `any(k in a..b, P)` where it holds for one. `P` is a conjunction of comparisons of `Int64` sums of names, literals, `k` and elements `xs[i]` of an `Array<Int64>` at `k`, a name or a literal, and of calls that answer `Bool`, negated or not, whose arguments are names, `k` and elements of an array of any type at an `Int64` sum of `k`, names, lengths and literals, as `k - 1` or `xs.length - 1`. A comparison may be `!=` or stand under `!`, so `all(k in 0..xs.length, xs[k] != key)` says that no element is the key (`tests/check/a_search_that_misses_says_no_element_is_the_key.vyrn`). A loop invariant may guard a quantifier by a conjunction of comparisons, `ys.length >= 1 ==> all(k in 0..above.length, !before<O>(above[k], ys[ys.length - 1]))` (`tests/check/a_loop_invariant_guards_a_quantifier.vyrn`). A result clause of a `Bool` function may guard a quantifier by `value ==>` or `!value ==>`, so std/sorting's `sorted` states both directions of its meaning: `(value ==> all(k in 1..xs.length, !before<O>(xs[k], xs[k - 1]))) && (!value ==> any(k in 1..xs.length, before<O>(xs[k], xs[k - 1])))`. Where the result is an `Option`, a `Result` or a union, `value == N ==>` guards one by the variant `N`, so a search states that nothing is there where it answers `None`: `value == None ==> all(k in 0..xs.length, xs[k] < key)`. The quantifier may read an integer the variant holds, by a name the guard gives it: `value == Some(i) ==> all(k in 0..i, xs[k] < key)` (`tests/check/a_quantifier_reads_what_the_variant_holds.vyrn`). A caller that matches on the answer uses it (`tests/check/a_result_that_finds_nothing_states_a_quantifier.vyrn`). To the proof a call a quantifier makes is a relation that the body's calls of it compute: the proof holds for every relation, so for the one the function computes, and the checker refuses a clause that calls a function with an effect. `before<O>` is an order's relation, so the proof may also read that it never holds both ways, and that `before<O>` of an order whose keys start with those of `A` holds where `before<A>` does, and that what an order does not put after chains: where `y` is not before `x` and `z` is not before `y`, `z` is not before `x`. std/logic/body-model's `oneWay`, `inTurn` and `level` state them. A value of a type parameter is a word the body only moves and hands to calls, and its `==` may answer anything, so a generic function's body as written is proved once for every type, and its instances rest on that proof. Nothing checks a quantifier at run time, so a body that states one is proved by `vcgen` with or without a `proof` block, or refused (`examples/maxof.vyrn`). A body may store an element of an `Array<Int64>` parameter, `push` onto it and `pop` from it, the popped value bound or dropped, and a quantifier reads the array as written (`examples/fill.vyrn`). A record's fields are names of their own to the proof: a body may build a record, copy it, read and store its fields, and a clause may read them, so an index read through `at.lo` is proved in range (`examples/span.vyrn`). A sum's tag and payloads are names of their own too: a body may build a variant, copy it, `match` on it, bind its payloads and return it (`examples/options.vyrn`). A union of records is such a sum: a member is a variant and its fields are the payloads (`tests/check/a_union_is_a_sum_to_the_proof.vyrn`). A body may divide by a positive literal, and a proof shows each turn of a loop shrinks its measure, so a halving search proves its reads in range and its end (`examples/search.vyrn`). Where a premise says that an array of `Int64` rises at each step, `all(k in 1..xs.length, xs[k - 1] <= xs[k])`, or falls at each step, the proof compares any two of the elements it covers, so a binary search that first asks a function that states this proves that every element before its split is below the key and every element after it above (`tests/check/a_binary_search_splits_a_rising_array.vyrn`). The same holds of an array of any type in an order `O`, where a premise says that no element is before the one ahead of it, as std/sorting's `sorted<O>` does (`tests/check/a_search_splits_an_array_sorted_by_any_order.vyrn`). A parameter clause states no quantifier, but one that calls a function gives the body what that function's result clause states, so a parameter `where sorted<Asc<Int64>>(value)` is in order from the first row (`tests/check/a_sorted_parameter_orders_its_elements.vyrn`). `before<O>` of an order whose one key is an integer element is `<` to the proof, or `>` where the key falls. With both, `examples/search.vyrn` proves that `None` means no element is the key. `vcgen` proves a quantified goal by taking a fresh `k`, reading each quantified premise at it, splitting the last value off a range, and taking a witness from a premise, a name of the range or a small literal. A quantifier anywhere else is refused: ``a quantifier `all(k in a..b, P)` or `any(k in a..b, P)` stands only as a conjunct of a loop invariant or a result clause, guarded by `value ==>` or `!value ==>` where the result is a `Bool`, or by `value == N ==>` where `N` is a variant of it, as `None` is of an `Option`, and `P` is a conjunction of comparisons of `Int64` sums and of calls that answer `Bool`, negated or not, whose arguments are names and elements `xs[k]`, `xs[k + 1]` or `xs[k - 1]` ``.
- A `decreases(m)` conjunct of the clause is the loop's measure: `while k > 0 where k >= 0 decreases k { k = k / 2 }`. `m` is an `Int64` sum of the loop's names. Where the guard holds, `m` is at least zero, and each turn ends with `m` below its value where the turn started, so the loop ends. Each is proved and never run, or the program is refused: ``the measure of the loop on line 4, `k`, may not fall on a turn that ends on line 5``. A loop that states a measure ends, as a counter loop does, so it passes the kernel and erasure rules. `old` and `decreases` are no reserved names: a module may declare `fn old`, and call it anywhere but in the `where` of a function, a parameter, a `let` or a loop, where `old(..)` and `decreases(..)` are always the clause's words.
- A looser `let` removes a promise and keeps its facts: after `let mut ys: Array<Person> = ps` the push is accepted, `ys` is sorted until the push, and a later `let` may promise the order again while it holds. A `let` without a clause promises nothing, so a write that breaks a fact is refused only where a fact is needed.
- A parameter clause needs a call to check it, so a function with one is not a function value, takes no `fn` parameter, and is not a `gen fn` or an `export extern fn`, which the host enters by name.
- A run of consecutive statements that store into (assign, push onto, or otherwise modify) the fields of one record with a trailing `where` is a group. The rule is checked once, after the group's last statement, with the trap of any boundary; the prover drops the check where it proves the rule, as when each column grows by one from equal lengths. Any other statement ends the group, so `c.a.push(1)` then `print(c.a.length)` checks `c` before the `print`. An `if` or a `match` whose branches store into a group open before it continues the group, which is checked at the end of each branch that falls through, so a path that leaves the rule false is refused; a loop body checks its own. A group whose check fails on every run that reaches it is refused: after that push, `c.a` is longer than `c.b`.
- Between a group's first store and its check, nothing reads the record whole. When the record is a `modify` parameter, the group also calls no function the program declares and no function value, and has no `?`, because the caller would see the record with the rule unchecked. A `?` or a trap inside the group leaves a record the function owns unobserved, so both are allowed there. A `return` statement ends the group, so the check runs before it.
- An element of an array field the rule reads only as `.length` is assigned in place with no check: `c.xs[i] = v` keeps every length. A store into a field of module state, or into a field of a nested record with its own rule, is refused; rebuild the record.
- A refinement type takes no type parameter: `type Small<T> = Array<T> where value.length <= 3` is refused. A record with a `where` over its fields may take one. Its rule is checked as a plain record's is, at each instance: where a value is made, where a store changes a field, and where another record is passed as one.
- A value of a refinement type decays to its base type, so a `Port` is usable as an `Int64`. `let mut n: Int64 = port` holds an `Int64`, and with no type written `n` is a `Port`, whose rule each store checks. A refinement type over any base is a type of its own: `type Small = Array<Int64> where value.length <= 3` too. It has the functions and the protocols of its base: with `type Tone = String where value =~ "soft|solid"`, a `Tone` has `startsWith` and `replace`. A function or an `impl` of its own is nearer than its base's.
- A value of a refinement type is read through its base, never written through it. Handing it to a `modify` parameter of its base is refused unless the callee's result clause states each conjunct of the rule over that parameter, so each return proves it again: `` `grow` argument 1 takes Array<Int64> to write, and a write could break the rule of `Small` ``. A store into its elements and a removal such as `pop` are refused; an assignment of a whole value, which `s.push(v)` is, proves the rule. A `consume` parameter of the base takes it: the caller holds no value of the refinement type after the call.
- In a generic body `v + v` over `v: T` is a `T`. An instance whose `T` is a refinement type checks the rule at the operator and traps where it fails: with `type Port = Int64 where value < 10`, `twice(Port(8))` traps in `fn twice<T: Num>(v: T) -> T { return v + v }`.
- Branches of an `if` or arms of a `match` of different scalar refinement types over one base join to their union. `if fast { Port(8080) } else { Age(30) }` is a `Port | Age`: an `Int64` where `Port`'s rule or `Age`'s holds. Each branch proved its own side, so the join adds no check.
- A union is written `Port | Age` in any type position: an annotation, a parameter, a return, a record field, a type argument and an alias (`type Open = Port | Age`). `|` binds loosest in a type, so `Option<Port | Age>` holds a union and `fn() -> Port | Age` returns one.
- Each member is a scalar refinement type, or a union of them, over one base. A record, an array, a type parameter and a member over another base are refused, each with one sentence. A union lists each member once, in source order, and a union of unions flattens. A member equal to the base absorbs the rest, so `Port | Int64` is `Int64`, and a union of one member is that member. Record and array refinement types, and types over different bases, do not join.
- A written union is a refinement type whose rule is the `||` of its members' rules. Every boundary checks it, and a raw base value that satisfies no member traps with ``validation failed for `Port | Age` ``. A value of a member type, or of a union of its members, fits with no check, and a constant or an interpolation proven in one member costs nothing. A union decays to its base, and where a `Port` is required it is checked at the boundary, as an `Age` is.
- A string, an integer or a boolean literal is a type: the one value it spells. `type Method = "GET" | "POST"` holds two strings, `type Circle = { kind: "circle", r: Int64 }` a field of one value, and `404 | 500`, `-1` and `true` are types as well. An integer past `Int64`'s maximum is a `UInt64`. It stands wherever a type does: `Array<"GET" | "POST">`, `Option<404>`, a `Map`'s key.
- A literal type is a refinement type over the literal's base with the rule `value == "GET"`, so all of the above holds of it. `m: Method` is usable as a `String`, a constant outside the type is refused with ``"get" does not satisfy `Method` ``, and any other `String` is checked where it crosses. As a type argument, one integer literal alone is a constant where the parameter is one (`Array<Int64, 8>`).
- `==` and `!=` between a constant and a value whose rule the constant fails are refused, because the answer never changes: ``a `Method` is never "get" (predicate `where value == "GET" || value == "POST"` is false), so this comparison is always `false` ``. The rule holds for every refinement type: `0 != p` for a `Port` too.
- A union has no name of its own, so it has no constructor and no `?` form. An alias of one is transparent: `Open` and `Port | Age` assign to each other. A `where` over a union is refused, as over any non-scalar base.
- A join decays to its base in every pass after the checker. So where a join meets a written union the boundary check runs, and a `let mut` binding of a join holds its base.
- An alias without `where` is transparent: `type Id = Int64` names `Int64`, and each value assigns to the other. It names a type with its arguments too, and may take its own: `type Row = Array<Float32, 4>`, `type Vec<N: UInt32> = Array<Float32, N>` (`examples/shortnames.vyrn`). It names another alias too, but not itself, and not a type with a `where`. An alias of a record with arguments builds the record: after `type Names = Bag<String>`, `Names { .. }` is a `Bag<String>` and `Names.of(xs)` calls `Bag`'s `of`. Each argument the alias writes holds, so after `type Circle<T> = Ball<T, 2>` a `Circle { .. }` with a place of 3 numbers is refused. A message and a hover name such a type by its alias, `Circle<Float64>`. An alias of a union with arguments is that union, with its methods. An alias of a number converts as the number does: after `type Id = Int64`, `Id(x)` is `Int64(x)`. No other alias has a constructor. A distinct type is a refinement type, or a generic record applied to another argument (see Records). A record with one field is not distinct: it fits wherever a record with that one field is wanted.
- A `String` type whose patterns no string matches, such as `"a^b"`, is refused at its declaration: no value of it exists.
- A `String` type whose regular expression denotes a finite language is a finite string type. A pattern with an assertion is a regular language like any other, so it takes part in the proofs below. An interpolation whose holes are all finite types has a finite type too, and assigning it to a refinement type over `String` is proven by automaton containment at compile time, or refused with the key that escapes.

`schemaOf<T>()` reads a refinement type's declaration at compile time and answers a `Schema` record: name, base type, `///` doc, bounds, `multipleOf`, length bounds and pattern. `jsonSchema<T>()` writes the JSON Schema document for any type, a union's as the `anyOf` of its members' schemas, a union of records as their `oneOf`, a literal type's as its `const`, and a union's of literals as their `enum`. The `///` of a type and a field is its `description`, and an import of the document gives it back; `///` on a union's record with no field turns an `enum` of names into a `oneOf`, because a name in an `enum` holds no description. `schemaOf` of a union is refused, because one `Schema` describes one declaration. Either is refused over a type whose rule calls a function, because no schema keyword states a call. Either is refused over a type parameter, because the answer is computed where the call is checked. Neither is runtime reflection: the compiler computes the answer, and types are erased before the program runs.

### Proofs

A proof is code the program already has: a parameter clause, a result clause, a refinement type, a `let` clause, and a function whose result clause states one step. The prover sums at most two premises, three for a check's goal. A chain longer than that is split by a helper whose result clause states the middle step, so each caller's proof is short.

```vyrn
fn half(d: Int64 where value >= 1, n: Int64 where value >= d) -> Int64 where value >= 0 && value < d && value < n {
    return d / 2
}

fn mid(xs: Array<Int64>, lo: Int64 where value >= 0 && value < xs.length, hi: Int64 where value > lo && value <= xs.length) -> Int64 where value >= lo && value < hi && value < xs.length {
    let q = half(hi - lo, xs.length)
    return lo + q
}
```

- `half` bounds half a width by the array's length, and `lo` states that it is in range, so `lo + q` is a sum the compiler shows stays within `-2^62..=2^62`. In `mid`, every clause check and the result clause are proved, and a binary search that calls `mid` runs no index check (`examples/bsearch.vyrn`).
- A sum or difference states a fact only where the compiler shows it exact. Elsewhere it may wrap, and `vyrn why --cost` says ``the sum `a + b` may wrap``.

A `theorem` states a proposition over its parameters and proves it with tactics, in the logic, which is Lean 4's type theory. It emits no code of its own, and a build may use it to run cheaper code (below). [tactics.md](tactics.md) says what each tactic does.

```vyrn
theorem oddSumSquare(n: Nat) where oddSum(n) == n * n {
    induction n {
        Zero => simp(oddSum),
        Succ(k), ih => simp(oddSum, ih) ring,
    }
}
```

- The tactics are `intro(a, b)`, `exact e`, `apply e`, `rw(equations)`, `simp`, `simp(definitions and equations)` (a definition by its name, or an operator's by its type's member, as `simp(Nat.add)` for `+` on `Nat`), `ring`, `rfl`, `omega`, `decide`, `turns`, `induction x { arms }` and `cases x { arms }`. Each is a word only at the start of a tactic. A term `e` is a name, or one applied to arguments as `exact comm(a, n + 1)`: each argument is a proof or a value, the types and what their bounds give are found from the arguments, and an argument of another type is refused with both types (`a_tactic_takes_a_theorem_with_its_arguments.vyrn`, `a_tactics_argument_of_another_type_is_refused.vyrn`). A value reads the theorem's parameters and an arm's fields, and a name `intro` binds only by itself. An arm names a constructor, its fields, and then its induction hypotheses. `cases` on a proposition over the theorem's parameters and the fields an enclosing constructor's arm binds, as `cases a <= b { true, h => .., false, h => .. }`, splits on its decision: the arm `true` holds it as `h`, the arm `false` its negation, and each `if` on it takes that arm's branch. `simp` also takes an `if` to a branch where its condition is `a == a`, or a hypothesis or a fact `simp` is given states it or its negation, either way round. `rw` and `simp` rewrite by an implication `p ==> a == b` where a hypothesis states `p`, so an induction hypothesis under a premise rewrites once the premise is introduced. A type parameter bounded by `Eq` in a logic function or theorem, as `fn get<K: Eq, V>`, gives a logic function `K`'s own `==`, and gives a theorem with it the two laws of std/logic/lawful-equality's `LawfulEq`, so the theorem reads that `==` as equality; a call at a concrete key type passes the `==` and laws that type's impls prove. Any other bound gives the theorem what its protocol states: under `<T: Sum>`, `a + b` and `a.none()` read `T`'s members, and a tactic cites a law or a member as `T.swap` or `T.none`. A member with no receiver is called through its type: `Self.none()` in a protocol's own theorem, `T.none()` under a bound and `Length.none()` at a declared type (`a_law_names_a_member_without_a_receiver.vyrn`). A theorem under a bound applies at each type whose impls have the members and prove the laws, and at a type parameter bounded alike; at any other type the refusal names the member or law no impl gives (`a_theorem_reads_the_laws_its_bound_states.vyrn`, `a_type_without_the_laws_gets_no_theorem_under_the_bound.vyrn`). `ring` closes an equation, and `omega` an equation or order from the linear hypotheses, over any type with std/logic/arithmetic's laws: `Semiring` for `ring`, `Ordered` for `omega`, and `Natural` where nothing is below zero. std/logic's `Nat` and `Int` prove them (`Int`'s `+`, `*` and `<` are std/logic/arithmetic's, so a file that uses them imports it), a type parameter may be bounded by them, and a program's type gets both tactics by proving them (`ring_and_omega_prove_for_any_type_with_the_laws.vyrn`, `ring_and_omega_prove_for_a_programs_own_type.vyrn`). The logic never takes a runtime `Eq` impl for equality: a fact about a runtime value rests on the impl's proof of the law. `;` may separate two tactics.
- std/logic's types exist only in proofs. A function that holds one in its signature is a logic function: it emits no code, and no run-time rule applies to its body. A run-time body that holds one is refused: ``a `Nat` exists only in proofs, and a run-time body cannot hold one``.
- A run-time integer of any width is an `Int` of the logic, its value, so `==` and the order of two of them are those of their values; std/logic must be imported. `+`, `-` and `*` on a run-time integer wrap at its width, so a theorem reads each as a function of its operands and knows nothing more of its answer: `a == b ==> a + c == b + c` proves, `a + a == b + b ==> a == b` does not. A premise may not quantify over a run-time integer or a `String`, itself or in a record, a type argument or a function's claim: the model holds more values than the type, so `(forall x: UInt8, x < 200)` as a premise would be false of the model where a run finds it true. The same holds of an equality of functions that take such a type, which quantifies over it, and of a claim on either side of an equality. Quantify over `Int` or a type parameter; a conclusion may quantify over any type. A literal in a claim fits its type, as one in a body does. A record's constructor is `mk` in an arm of `cases`.
- A record or a union the program declares is a type of the logic, and so is `Option`, which every program names: the elaborator declares its inductive from its Vyrn source, a constructor per variant, or one taking a record's fields in order, so `Pair { first: a, second: b }` builds one and `p.first` reads one (`compiler/vyrn-cli/tests/check/a_theorem_reads_a_record_and_an_option_of_the_program.vyrn`). `simp` reads a field of a built value as the value. Where the logic already holds an inductive of the type's name, each constructor must have the type the source gives it, in order. A `consume` in a logic body is its operand, because the logic has no ownership. A record with a `where` clause is no type of the logic yet.
- A proposition may be defined by its rules: `type Reach(a: Nat, b: Nat) -> Prop = { Here(n: Nat) where Reach(n, n), Next(m: Nat, n: Nat) where Reach(m, n) ==> Reach(m, Succ(n)) }` holds where a chain of its rules gives it and nowhere else. A rule states its claim as a theorem does, its parameters and then `where`, and the claim concludes the proposition itself. `apply Next` uses a rule, `cases h` splits a proof `h` into the rule that gave it, and `induction h` adds a hypothesis for each proof the rule was given; where an argument of `h` is no name of its own, as in `Reach(a, Zero)`, each arm also holds the equation that ties it to the rule's, after the rule's fields. A rule may also name the proposition's own parameters, as `type Equal<T>(a: T, b: T) -> Prop = { Refl where Equal(a, a) }` does: every rule then passes that parameter, and those before it, on as they are, and a split leaves them as they stand (`a_rule_holds_the_parameters_it_names.vyrn`, `a_rule_that_changes_a_parameter_it_names_is_refused.vyrn`). A proposition with no rule, `= {}`, has no proof, so `cases h {}` closes any goal. A proposition takes type parameters and functions as a logic function does, an importer reads one as it reads a type, and only a proof holds one (`compiler/vyrn-cli/tests/check/a_proposition_by_its_rules_is_proved_and_split.vyrn`). A rule may be given a proof of its own proposition and may not take one as a premise's premise, and two propositions may not name each other (`a_proposition_whose_rules_have_no_least_proof_is_refused.vyrn`). A rule that takes a run-time integer or a `String` is a quantifier over it, so a theorem's statement may name the proposition only where that value is an argument of the rule's conclusion (`a_rule_over_every_fixed_width_integer_is_refused.vyrn`).
- A theorem's statement and a logic function may take a function as a parameter (`f: fn(A) -> B`) and call it, pass a lambda `x -> e` where a function is wanted, and state `forall x: T, p` (`compiler/vyrn-cli/tests/check/a_theorem_reads_a_function_parameter_a_lambda_and_a_forall.vyrn`). Each declaration's kernel name is its module path and its written name (`std.logic.Nat`, `local.app.num.grow`, `root.Nat` for the root file, a std module's own path where it is the file checked, and a theorem's likewise), so a program's own `Nat` is its own type and never std/logic's (`a_programs_own_nat_is_its_own_type_in_the_logic.vyrn`).
- A theorem reads logic functions: a function over std/logic's types, the program's records and unions, and `Bool` whose body is `return e`, where `e` is built from parameters, literals, constructors, calls of logic functions, `+` and `*`, `if` expressions, and a `match` on a parameter whose arms call the function again only on a field of the matched constructor, with any other arguments (`examples/structural.vyrn`). An arm may hold a `match` on another local, which splits without recursing. `examples/oddsum.vyrn` is the whole proof. A body may also bind a value once with `let`, which stands for its value in the statements after it, and branch with `if` statements that each end in `return` or fall through to the statements after them (`examples/branch.vyrn`); a condition needs a decision in the logic. A `let mut` name written again, by `=` or by `push`, stands for its new value in the statements after the write, and a name a block declares ends with the block. Any other statement is refused: ``theorem `t` is not proved: `f`'s body holds a statement at line 4 the logic has no meaning for: it reads `let`, `if`, `return`, `for` over an array and the write of a whole name ``. `x.copy()` is `x` if no part of its type has an `impl Copy`. A type's own impl is read as its body says, and any other copy is a value the logic knows nothing of, so a theorem about a type parameter `T` states what it needs: `(forall a: T, a.copy() == a) ==>` (`compiler/vyrn-cli/tests/check/a_theorem_reads_the_copy_a_type_writes.vyrn`). A call of a function with a `modify` parameter is refused too, because a call in the logic only answers a value (`compiler/vyrn-cli/tests/refusals/r232_a_theorem_reads_no_call_that_changes_its_argument.vyrn`).
- An `Array<T>` is the list of its elements in the logic, a `List<T>` of std/logic, so `xs.map(f) == mapped(xs, f)` may compare an array with what a logic function over lists answers. A theorem reads the real body of a function that loops over an array with `for`, with `break`, `continue` and `return` inside it, std's own included. The tactic `turns` proves a claim about such a loop: it opens the claim as it stands before the first element, and then that one turn keeps it. The turn's goal is introduced as `intro(before, x, rest, more, out, sofar, next)`: the elements read, this one, those left, what follows the turn, a name for each value the loop writes, the claim so far, and that the claim after this turn is enough (`examples/mappedloop.vyrn`). A `while` loop has no meaning in the logic yet. The program must also call the member of an array, `map` here, outside its theorems.
- A claim is a proposition: `==`, `!=`, `<`, `<=`, `>` and `>=` of two values, `&&`, `||`, `!` and `==>`. `a.m(b)` calls the member `m` an impl gives `a`'s type, so `a.eq(b)` is std/logic's `Eq` member on `Nat`. Where a body wants a `Bool`, as `return a == b` does, `==` is the type's own `eq`, and `simp` reads `(a == b) == true` as the claim `a == b` where the type's `==` is proved lawful. A premise that equates two different constructors, as `Zero == Succ(n) ==> p`, refutes itself: `simp` closes it (`compiler/vyrn-cli/tests/check/a_body_returns_a_decision_and_a_claim_calls_a_method.vyrn`). An order on a type of the logic reads its `Ord` impl: `a < b` is `a.less(b) == true`, and `a <= b` is `b.less(a) == false`, so `simp(Nat.less)` unfolds either. `omega` proves an equation or an order of linear arithmetic from the equations and orders among the hypotheses, and `decide` has the kernel evaluate a proposition with no free name (`examples/linear.vyrn`). Each refuses a false claim: ``theorem `wrong` is not proved: `omega` finds no linear proof, at the goal `...` ``.
- A logic function or a theorem may take type parameters, as `theorem appendNil<T>(xs: List<T>)` does. A call's type arguments are inferred from its arguments' types and the type its context expects.
- A tactic names an earlier theorem as it names a hypothesis: `simp(reverse, appendNil)` rewrites with it, and `rw`, `exact` and `apply` use it, its parameters inferred by matching or given, as `trans(a, b)`. A name a tactic binds shadows a theorem's or a function's (`a_tactics_own_name_shadows_a_theorem.vyrn`). A theorem is private to its module unless it is marked `export`, as a function is, and another module cites it by the name an import binds: `import { lengthSnoc as grows } from "std/logic/array-model"`, or `laws.swap` under `import * as laws` (`compiler/vyrn-cli/tests/check/a_theorem_is_cited_by_the_name_its_import_binds.vyrn`, `a_theorem_no_import_names_is_refused.vyrn`). A claim and a tactic name a function and a type by what the imports bind too, as `len(xs)` under `import { lengthOf as len }` or `seq.lengthOf(xs)` (`a_theorem_names_a_function_as_its_module_imports_it.vyrn`). A theorem an impl proves needs no import of its own: it is cited by its type and name, as `apply Nat.sound` for std/logic/lawful-equality's `impl LawfulEq for Nat`, and a proof the protocol gives cites what the protocol's module may. An imported theorem is proved where a proof first cites it, or in a build that may replace code by it, so a check proves none that nothing cites (`a_theorem_cites_a_theorem_an_imported_impl_proves.vyrn`). `examples/reverse.vyrn` proves that reversing a list twice gives it back. `examples/isort.vyrn` proves that insertion sort over a `List<Nat>` returns a sorted permutation of its input, and a twin that drops a value or swaps the comparison is refused at the goal it leaves open.
- A theorem that two values are equal lets a build run the cheaper one where the program has the other: with `theorem anyMapped<A, B>(xs: Array<A>, f: fn(A) -> B, p: fn(B) -> Bool) where anyOf(mapped(xs, f), p) == anyOf(xs, x -> p(f(x)))`, a program that writes the left side builds no array. It needs no mark, and a library's theorem works in each program that loads the library. The cheaper side has fewer loops or fewer arrays and no more of anything else that is counted. The code stays as written if it prints, writes, may fail or may not end, or if the program uses the array again. `vyrn why --cost` says at each place what a theorem saved or why it is not used (`examples/provedswaps.vyrn`).
- `vyrn check` refuses a theorem its tactics do not prove, naming the first goal left open in Vyrn, each hypothesis by the name the theorem gave it: ``theorem `t` is not proved: no tactic closes the goal, at the goal `k: Nat, ih: oddSum(k) == k * k |- oddSum(k) + 2 * k + 1 == Succ(k) * Succ(k)` ``. Only the logic kernel's acceptance of the proof term counts.

A project demands a proof of every check in a module by naming it in the `proved` key of `vyrn.von`: `Project { main: "main.vyrn", proved: ["core/**", "scan.vyrn"] }`. Each entry is a glob relative to the project's directory: `*` and `?` match within one name, and `**` matches any number of directories.

- A check that a body of such a module keeps is refused with its reason and the fix, if one exists: ``` the index check stays at run time, and this module is in `proved` (vyrn.von): it needs `i >= 0`, and `i` is a parameter, so the function cannot know what its callers pass; add `where value >= 0` to `i`, and each call checks it where the caller cannot show it ```.
- The proof reads the body, the clauses, the refinement types and the declared result clauses of the callees. A fact the compiler infers about a callee does not count, so a callee's result needs its clause written: `-> Int64 where value < hi`.
- A parameter's clause is the module's boundary. A call from a module outside `proved` keeps its clause check at run time; a call inside one must prove it.

The emitter erases a call whose result is `Unit` or unused when its callee, after elision, has an empty effect set, takes every parameter by `read`, is trap-free, is not recursive, runs only loops that end (a counter loop, or one that states a measure) and calls only such functions. Such a call writes nothing, traps nowhere and ends, so the program prints the same without it. A lemma whose clause the compiler proves costs no call at run time; its arguments are still evaluated.

- `vyrn why --cost` prints each lemma call that stays with the first rule its callee fails: ``call kept: `down(..)`, because it is recursive``.
- A recursive lemma runs: no measure shows that its recursion ends.

### Waiting

A function waits when it reaches a host wait: `sleep` from `std/task`, `fetch` from `std/fetch`, or a call of a function that waits. Nothing declares it: the compiler infers it as it infers every effect, and `await` marks each call that waits.

```vyrn
import { Duration } from "std/time/duration"
import { sleep } from "std/task"

fn pause(ms: Int64) -> Int64 {
    await sleep(Duration.millis(ms))
    return ms
}

fn twice(ms: Int64) -> Result<Int64, String> {
    let first = await pause(ms)
    return Ok(first + await pause(ms))
}
```

- `sleep(time)` is due `time` after the deadline of the wake its task runs in, or after the start of the program or of the request: the time the task computes before it counts against the sleep. So a loop of work and `sleep` keeps its rate, and the order of wakes is the same on every host and machine.
- `await` marks the call after it, as `consume` marks a place. `await f(x)?` is `(await f(x))?`. It takes no name from programs: `let await = 1` is a binding, and `await(x)` is a call of it.
- A waiting call without `await` or `fork` is refused, and its fix says to write `await` to wait for it there or `fork` to run it in a task of its own. `await` before a call that does not wait is refused too, so the mark stands exactly where other code may run.
- A call through a function value, one that passes a function value into a body that calls through one, a call of a member on an `any P` and a call of a function that awaits any of these wait or not by the value. Its `await` is never refused: where the value does not wait, the call finishes at its start. So `twice(x, f)` with `await f(x)` takes a waiting function and a lambda alike. The same holds for a member of a bound: `await db.query(q)` with `db: D` and `D: Database` is accepted for every `D`, and finishes at its start for a type that never waits.
- A `gen fn`, a module-state initializer and a `where` predicate cannot wait: a build is deterministic, state is set before `main` runs, and a predicate calls only comptime-pure functions.
- Other tasks may run while one waits, so an `await` may write every `let mut` of a module. It ends every borrow of such state and every fact about it, as a call that writes it does: a borrow of a field of it held across an `await` and read after it is refused. Such state may be lent to a call that waits if the callee reads it only before its first wait, because no other task runs until then. Otherwise the call is refused, and so is one that takes it as `modify`. A module-level `let` without `mut` never changes, so a borrow of it lasts across an `await`.
- `vyrn why --cost` shows `waits` in a function's effect set, and the editor's hover of a function that waits says so.

Waiting code runs the same on every engine. A `main` that waits is the first task, and each call of an `export extern fn` that waits starts one more, whose result the host reads once the task ends; a call from Vyrn code is an ordinary awaited call. The host delivers each completion through the module's `__vyrn_wake`, and the module resumes the task that waited on it, in the order the completions arrive. So the same deliveries print the same bytes everywhere.

- A cancelled wait ends its task where it waited. Each function on the task's path releases what a `return` there would release, its callers do the same, and a cancelled `main` exits 1 once every task that still runs has ended.
- `fetch(req)` from `std/fetch` sends an HTTP request and waits for the whole response: `Ok` of a `std/http` `Response`, or `Err` of a `FetchError` (`BadUrl`, `Unreachable`, `Untrusted`, `BadResponse`, `TooManyRedirects`, `BodyTooLarge`). A body may take 64 MiB, or the `most` bytes the call states: `fetch(req, most: 1 << 30)`. It follows up to twenty redirects, and `fetchOnce(req)` follows none. A connection stays open for the next request to its origin, for a minute at most. A fetch that a `race` or `timeout` cancels is aborted on the host and, as any cancelled wait, yields no value. `fetchText(url)` is the body of a `GET`.
- `std/sockets` waits for sockets: `Connection.open(host, port)`, `c.read(most)`, `c.write(bytes)`, `Listener.open(host, port)` and `l.accept()` for TCP, `openPath(path)` for a Unix socket, `Datagrams` for UDP and `lookupHost(name)`. Each answers a `Result` whose error is a `NetError`. A read that a `timeout` cancels, or `c.readWithin(limit, most)`, leaves the connection and its bytes as they were. `c.directions()` gives the two directions to two tasks. `any Socket` holds a `Connection` or a `TlsConnection` of `std/tls`, and an import of `Socket` brings the methods of both. The release of a connection, a listener or a `Datagrams` closes it.
- `connectWebSocket(url, headers)` from `std/web/websocket-client` opens a WebSocket and waits for its handshake: `Ok` of the `WebSocket` a server's `ws` function gets, or `Err` of a `FetchError`. An open socket is a task that runs, so the program does not end before `close`.
- `runCommand(c)` from `std/process` starts a program and waits until it ends: `Ok` of a `CommandOutput` with its exit code and what it wrote, or `Err` of a `CommandError` (`CommandMissing`, `CommandDenied`, `CommandFailed`) where it did not start. No shell reads the arguments. A cancelled wait kills the program.
- `stopSignal()` from `std/process` waits until the program is asked to stop, by Ctrl+C or SIGTERM. While a task waits there, the request does not end the program; the next one does, unless a task waits again. A request that came for a wait that was cancelled goes to the next call.
- What `print` wrote shows before the program waits, and after each wake.

#### Tasks

`fork f(x)` starts the call in a task of its own and yields a `Task<T>`, where `T` is the call's result. The fork runs the task to its first wait, then the caller goes on. `join(t)` from `std/task` waits for the task and returns its result; `cancel(t)` ends it where it waits, releasing what it holds, and does not wait. The handle is the right to the result: releasing it gives up the result, and the task runs on.

```vyrn
import { Duration } from "std/time/duration"
import { sleep, join, cancel } from "std/task"

fn pause(ms: Int64) -> Int64 {
    await sleep(Duration.millis(ms))
    return ms
}

fn main() -> Int64 {
    let a = fork pause(30)
    let b = fork pause(10)
    let x = await join(b)
    cancel(a)
    return x
}
```

- `fork` marks a call, as `await` does: a call of a declared function or a method. `fork` before anything else is refused: ``fork` starts a call in a task of its own, and `n` is no call``. `let fork = 1` is a binding, and `fork(x)` a call of it.
- A task holds nothing it could outlive, so `fork` is refused through a function value, over a call specialized on one, inside a `region`, and of a call whose result holds a `Scoped` value: ``fork` cannot start a task inside a `region`: the task may outlive the region's arena``.
- The task owns every argument, as a `consume` parameter does: a named heap argument moves into it, and a `modify` argument is refused, because the task may outlive the place.
- A call that does not wait is refused: ``fork` starts a call that waits, and `square` does not wait``.
- Forking does not wait, so a function that only forks does not wait. The task runs to its first wait and no other one runs meanwhile, so a `fork` ends only the borrows of what its task may store. A forker that joins waits, by `join`.
- A `Task<T>` is an owned value, not a must-use one. `drop t`, a store over it, `clear` and the end of its scope release it, and the task runs to its end: only `cancel(t)` ends a task early, so a task with no handle cannot be cancelled. A copy is refused, because two handles would release one task twice. Module state cannot hold a task, and a lambda cannot consume one it captures.
- `main`'s exit waits for every task that still runs, as Node's does, and the exit code is `main`'s.
- `joinOr(t)` from `std/task` is the cancel-aware wait: `fn joinOr<T>(t: consume Task<T>) -> Joined<T>`, where `Joined<T>` is `Done<T> | Cancelled<T>`. It waits for `t` as `join` does and answers `Done` of its result. If the caller is cancelled while it waits there, it answers `Cancelled(t)` instead of ending the caller: the code decides to cancel, keep or hand on `t`, and returns, and any other wait it reaches after that ends it there. If `t` was cancelled, the caller is cancelled where it waits, as by `join`.
- A task cancelled where it waits releases what a `return` there would, and the tasks its released handles name run on. If the host cancels a task's wait, the task ends cancelled. Its owner learns it only by waiting for it: a `join`, `both`, `race`, `joinAll` or `room` that waits for the task is cancelled where it waits, and one that starts after the task ended is cancelled at once.
- Under `vyrn run`, a native build and the browser shim, a trap ends the program with its message, whichever task it happens in. A program that listens (`std/web/server`), `dev` and `test` end the trapped task alone: its `join` is cancelled, each task whose handle it held runs on without an owner, and the trap of a task no handle owns is logged.
- Tasks move in wake order, and a task's end readies only the task that joins it, so the same deliveries print the same bytes.

#### Running calls at once

`std/task` waits for several tasks at once, in plain Vyrn over `Task<T>`. `both` returns `Both { first, second }` once both tasks returned; `race` returns `First(a)` or `Second(b)` for the first to return and cancels the other where it waits.

```vyrn
import { Duration } from "std/time/duration"
import { both, race, sleep, Race } from "std/task"

fn page(id: Int64) -> String {
    let r = await both(fork getPosts(id), fork getLikes(id))
    return match await race(fork render(r.first, r.second), fork sleep(Duration.seconds(2))) {
        First(html) => html,
        Second(_) => "timed out",
    }
}
```

- The forks start in the order they are written, each to its first wait. The host's deliveries decide which task moves next, so the same deliveries print the same bytes.
- `race` takes the first task, in argument order, that has returned once both started; after that, the first to return. A loser that returned is released.
- If one task is cancelled, `both` cancels the other and is cancelled itself. `both`, `race`, `timeout`, `joinAll` and `room` wait as `joinOr` does: a cancellation of the caller while it waits there cancels their tasks, then the caller.
- `timeout(limit, t)` is `race(t, fork sleep(limit))`: `Some` of the result, or `None`, and `t` is cancelled where it waits.
- `joinAll(ts)` waits for an array of tasks and returns the results in index order; a `for` that forks one task per element and `joinAll` run a call per element at once.
- A `Group<T>` holds tasks of one result type, at most `n` running at once after `let mut g: Group<T> = Group.atMost(n)`: `await g.room()` before each fork waits until fewer than `n` run, `g.add(fork f(x))` adds the task, and `await g.join()` or `g.cancel()` ends them. Releasing the group releases its handles, and the tasks run on.
- A lambda waits as a function does, and a call that passes one to a `fn` parameter calls it directly.
- An `await` inside a `region` builds: the region has an arena of its own, so tasks that wait inside regions at once never share one ([memory.md](memory.md)).
- A call through a function value waits when its type waits (Function types), and is marked `await` as any waiting call is: `await handler(req)`.

### Function types

`fn(A, B) -> R` is a type. A function value can be a named function or a lambda, and it can be stored in a binding, a field, an array, a map, an `Option` or module state. A function value reads every argument, so a function with a `consume` or `modify` parameter is not a value of any `fn` type. A `fn` type may return a function value, as `fn(Int64) -> fn(Int64) -> Int64` does, or a type that holds one. It may not take one.

A `fn` type waits when a function of its signature that the program stores as a value waits; nothing spells it, because the compiler infers it as it infers every effect. Each call through a value of a waiting type is marked `await`, and a call without the mark is refused, naming the value: `` `f` waits, and its call has no `await` ``. A function that does not wait is a value of a waiting type too: its call finishes where it starts.

```vyrn
type Transform = fn(Int64) -> Int64

fn makeAdder(n: Int64) -> Transform {
    return x -> x + n
}
```

A `fn` parameter may bound what the function given for it does: `f: fn(T) -> R effects alloc + trap`. The words are an `intrinsic fn`'s ([Host interop](#host-interop)), and `effects pure` admits none. Every call is checked against the effect judgment, whatever it gives: a named function, a lambda, a stored value or a parameter of its own. A capture whose release has effects counts, because the function's copies release it. A failed check, such as an index out of bounds or a broken rule, is no effect, so every bound admits it. A parameter whose type is a type parameter may have the bound too, `f: A effects trap`, and takes a function of any parameters with it. `unbounded` is the effect of a loop that neither counts to a bound nor states `decreases(m)`, and of a function that can call itself, so a bound without the word takes only functions that end.

A lambda given to a bounded parameter may read the module state of its own module, although no bound admits it: the call reads the state once, where the lambda stands among the arguments, and the lambda captures it as it captures a local. In `cpu.fill(n, i -> heights[i])` the kernel gets `heights` as it is at the call. State that a function called by the lambda reads is still that function's effect.

A protocol's member may state the bound on a parameter. An impl that writes no clause there has the protocol's, and one that writes its own may admit more, never less: `` `impl Kernels for Narrow` takes a `f` in `fill` that may do less than `Kernels.fill` promises its caller: its `effects` clause lacks `trap` ``. A call on a value of the impl's type is held to the impl's clause, and a call on a union to the protocol's.

```vyrn
fn twice(f: fn(Int64) -> Int64 effects alloc + trap, x: Int64) -> Int64 {
    return f(f(x))
}
```

`twice(x -> say(x), 1)`, where `say` prints, is refused: `` `twice` takes a `f` whose effects are at most `alloc`, `trap`, and the function given here also has `write-output`; the lambda calls `say` at line 9, which writes output at line 6 via `print` ``. The chain is the shortest one, and it ends in the program's own code.

### Running on several threads

`std/parallel` runs functions on CPU threads. Each is ordinary Vyrn code whose `fn` parameters are bounded by `effects alloc + trap + unbounded`, so the program prints what it would print on one thread.

| Call | Result |
|---|---|
| `parallelMap(xs, f)` | `f` of each element, in order |
| `parallelFilter(xs, keep)` | the elements `keep` holds of, in order |
| `parallelRuns(xs, size, work)` | `work` of each run of `size` elements, in order |
| `parallelReduce(xs, size, zero, f)` | each run folded from `zero`, then those answers folded; the grouping depends on `size` and the length alone, so a rounding `f` gives one answer on every host |
| `parallelBoth(a, b)` | `Pair { first, second }` of two calls |

```vyrn
import { parallelMap } from "std/parallel"

fn squares(xs: Array<Int64>) -> Array<Int64> {
    return parallelMap(xs, x -> x * x)
}
```

- No memory is shared. A job's captures and elements are copied to the thread, and its result is copied back, so a job must cost more than its copies. A plain loop adds an `Array<Float64>` faster than any split of it.
- A trap is the one a sequential run reports: the first in the order of the elements.
- `workers()` is the number of threads the host offers. `VYRN_WORKERS` sets it; the default is what the machine has. A browser page, a generator and a job itself have one, and then every call runs where it stands.

#### A thread that stays

`beside(body)` runs `body` on a thread of its own and returns a `Channel` to it. Each side sends values to the other:

```vyrn
import { beside, Channel } from "std/parallel"

fn double(channel: Channel<Int64, Int64>) {
    while let Some(n) = channel.wait() {
        channel.send(n * 2)
    }
}

fn twelve() -> Option<Int64> {
    let Some(channel) = beside<Int64, Int64>(double) else {
        return None
    }
    channel.send(6)
    return channel.wait()
}
```

- `send(x)` sends a copy and does not wait. It returns `false` if the other side is gone.
- `next()` returns a value that has arrived, or `None`. `wait()` waits for one, and returns `None` if the other side is gone. The program's other tasks do not run while it waits.
- A `Channel` that is released tells the other side that this one is gone. So `double` above returns once the program drops its channel. A thread that never returns ends with the program.
- `body` may also call C libraries (`foreign`), which a job may not. It does not print and reads no file.
- If the thread traps, the program traps at its next call on the channel, after it has received what the thread sent before.
- `beside` returns `None` in a browser page and under `vyrn run --profile`.

#### Parallel loops

`parallel i in dev.lanes(n) { .. }` runs its body once for each `i` from 0 up to
`n`, several turns at once. `dev` is a device of `std/gpu/kernels`:

```vyrn
import { Cpu, Kernels } from "std/gpu/kernels"

fn move(cpu: Cpu, x: modify Array<Int64>, v: Array<Int64>) {
    parallel i in cpu.lanes(x.length) {
        x[i] += v[i]
    }
}
```

The result is what the same loop gives with `for`, whatever the number of
threads. For that, each turn may write only its own elements of an array from
outside the loop, and the compiler must be able to prove it. The first write of
an array says which elements are a turn's:

| First write | Elements of turn `i` |
|---|---|
| `x[i + c]` | that one |
| `x[4 * i]` | the 4 from `4 * i` |
| `x[i * w + k]` | the row of `w` from `i * w` |

A turn may read any array the loop does not write, and its own elements of one
the loop writes. These are refused:

- an access that may reach another turn's elements
- a write of any other name from outside the loop, except to a total (below)
- a read of a whole array the loop writes
- `break`, `return` or `?` out of the loop
- a turn that prints, reads module state or has another effect than to
  allocate, trap or loop

If a turn traps, the program stops with the trap of the first such turn in
order.

The turns may also share totals. A total is an integer, by itself or in an
array or record, that the turns only add to:

```vyrn
import { Cpu, Kernels } from "std/gpu/kernels"

fn count(cpu: Cpu, bytes: Array<UInt8>, counts: modify Array<Int64>) {
    parallel i in cpu.lanes(bytes.length) {
        counts[Int64(bytes[i])] += 1
    }
}
```

Any turn may update any element, because integers wrap and so their sum is the
same in every order. `-=` works too. Instead of adding, all turns may join
values by one of `&`, `|` and `^`, as in `bits[k] = bits[k] | x`. A total may
not be a `Float32` or `Float64`, whose sum depends on the order, and no turn may
read it. Read it after the loop.

If the compiler cannot prove that two turns write different elements, `Claimed`
checks it at run time:

```vyrn
import { Claimed, Cpu, Kernels } from "std/gpu/kernels"

fn placed(cpu: Cpu, xs: Array<Int64>, to: Array<Int64>) -> Array<Int64> {
    let mut out = Claimed.of(xs.length, 0)
    parallel i in cpu.lanes(xs.length) {
        out[to[i]] = xs[i]
    }
    return out.take()
}
```

`Claimed.of(n, v)` makes `n` elements that each hold `v`. A turn may write any of
them and read none. `take` gives the array. If an element was written twice, also
by one turn, `take` stops the program:

```
error: 2 of 4 writes went to an element that was written before
```

An element may not own memory, as a `String` does. The check costs time: a
`parallel` loop that only moves 4,000,000 numbers this way on 4 threads takes
about as long as a plain `for` with no check. It gains when a turn computes more.

A `parallel` loop may be inside another. Every turn of an inner loop ends before
the next statement starts, so turns that work in groups can share what they
wrote. Here `half` holds the results of the first inner loop:

```vyrn
import { Cpu, Kernels } from "std/gpu/kernels"

fn mirrored(cpu: Cpu, xs: Array<Int64>, half: modify Array<Int64>, out: modify Array<Int64>) {
    parallel g in cpu.lanes(xs.length / 16) {
        parallel i in cpu.lanes(16) {
            half[g * 16 + i] = xs[g * 16 + i] / 2
        }
        parallel i in cpu.lanes(16) {
            out[g * 16 + i] = half[g * 16 + i] + half[g * 16 + 15 - i]
        }
    }
}
```

A turn may not read a written array through a name from before the loop, as `row`
after `let row = rows[0]`, because another turn may write what it reads. Copy the
element first: `let row = rows[0].copy()`.

On a GPU, the turns of an inner loop run at once too, and a fixed array that the
outer turn makes is memory they share. Here each block of 4,096 numbers gets a
table of its own:

```vyrn
import { filled } from "std/arrays/fixed"
import { Device } from "std/gpu"
import { DeviceArray, Kernels } from "std/gpu/kernels"

fn tables(dev: Device, xs: DeviceArray<Int32>, out: modify DeviceArray<Int32>) {
    await parallel g in dev.lanes(xs.length / 4096) {
        let mut seen: Array<Int32, 256> = filled(Int32(0))
        parallel i in dev.lanes(4096) {
            seen[Int64(xs[g * 4096 + i]) & 255] += 1
        }
        parallel i in dev.lanes(256) {
            out[g * 256 + i] = seen[i]
        }
    }
}
```

The inner loops wait for nothing outside the turn, so they have no `await`. The
rules for a write are the ones above: a turn writes its own elements or adds to a
total. A parallel loop inside an inner one runs its turns in order on a GPU.
Inner loops of this kind are faster on a GPU if the outer loop has up to about a
thousand turns. With more, `for` inside is faster (`docs/design/devices.md`).
`vyrn check` refuses an inner loop that a GPU may run if it reads an element
through a name from before it, as `row` after `let row = kept[g]`. Write
`let row = kept[g].copy()` instead.

The threads read and write the arrays where they are. The loop runs its first
turns on the thread that reached it, to see how long they take, and wakes other
threads only if the rest is worth it. So a short loop costs about what it costs
with `for`, and `x[i] += v[i]` over 4,000,000 numbers takes a third of the time
on 4 threads. Each thread adds to totals of its own, which are joined after the
loop.

If a turn allocates memory or calls a function that calls itself, each run of
turns is copied to a thread instead, and its elements are copied back. Of an
array the loop only reads, a thread gets the part near its turns if every index
is proved to be there, otherwise the whole array. Such a loop gains when a turn
computes much more than it reads, as 1,000 turns that count the words of a page
do.

On a GPU each turn is a lane of a kernel. The program waits for the GPU, so the
loop is marked `await`, and other tasks may run meanwhile:

```vyrn
import { Gpu } from "std/gpu"
import { Cpu, Kernels } from "std/gpu/kernels"

fn main() -> Int64 {
    let dev = Gpu.open() ?? Cpu.threads()
    let mut x = [1, 2, 3]
    await parallel i in dev.lanes(x.length) {
        x[i] = x[i] * 10
    }
    return x[2]
}
```

The next statement runs once every turn has ended. A loop that a GPU may run is
refused without `await`. One that only a CPU runs needs none, and no other task
runs until it ends. A turn holds no `await`.

Another task may change `let mut` state during the wait. So such a loop reads and
writes no state by its name, and a function may not be lent state as `modify` if it waits. Write an
array of the function's own and store it afterwards.

The arrays the loop reads and writes are copied to the GPU, and those it writes
are copied back. A `DeviceArray` the loop reads is there already, and one it writes stays there. Outside a kernel `await a.get(i)`
reads one of its elements and `await a.toArray()` all, and `a[i]` is refused. A turn may do
what a function passed to `dev.fill` may, so it allocates nothing, and the
elements it reads and writes are integers, `Bool` or, on a
`Gpu<Float32>`, `Float32`. Any other loop that a GPU may run is refused, also if the machine has
no GPU:

```
error: a device cannot run the `parallel` loop of line 7: it has `xs`, an array of `String`, which no kernel holds
```

If a turn traps, the GPU's results are dropped, and the program stops with what
the first such turn in order prints.

`for` always runs its turns one after another, and takes no `dev.lanes(n)`.

### Lazy fields

A record field typed `lazy T` holds a computation. The construction site passes a thunk; every read of the field runs it and yields a `T`. Nothing is cached, so two reads run it twice. `toJson` reads every lazy field.

```vyrn
import { print } from "std/io"

type Book = { title: String, body: lazy String }
let b = Book { title: "Dune", body: () -> loadBody(1) }
print(b.body)   // runs loadBody here
```

`lazy` is legal only in field position.

### Streams

`Stream<T>` is a linear sequence: produced once and disposed exactly once, on every path. The compiler checks this.

```vyrn
fn total(s: consume Stream<Int64>) -> Int64 {
    let mut sum = 0
    for v in s {
        sum = sum + v
    }
    return sum
}
```

- `std/stream` makes streams. `fromArray(xs)` takes the elements of an array, and `unfold(seed, step)` makes a pull-based one whose step reads and writes a `Cursor`; it may never end.
- A stream is disposed by `for v in s` (a `break` or early `return` also disposes it), by passing it to a `consume` parameter, by returning it, or by `close(s)` or `drop s`.
- A `consume` parameter carries the obligation into the callee. A `read` or `modify` parameter borrows the stream: the caller keeps the obligation, and the callee may not dispose of it.
- A stream that is never disposed is refused: "`s` is a `Stream` and is never disposed".

`std/stream` has the lazy combinators `take` and `merge`, and a stream maps and filters through its impls of `Mappable` and `Filterable`: `s.map(f)`. A user type takes the same obligation with `impl MustUse for T {}`, and its disposal is its `impl Owned` release.

### SIMD

`Simd<T, N>` holds `N` numbers of type `T` that are computed with together, and owns no heap. `T` is any integer or float type, and the `N` numbers fill 16, 32 or 64 bytes: `Simd<Float32, 4>`, `Simd<UInt8, 32>`, `Simd<Float64, 8>`. The `where` of its declaration in `std/simd` states those sizes (see [Generics](#generics-and-protocols)). Any other size is refused where the type is written, or at the call that gives a generic function that size.

An instruction computes with 16 bytes on every target. An operation on 32 bytes is two instructions and one on 64 bytes is four, and the vector stays in registers inside a function. A longer vector can still be faster, because the processor runs several of those instructions at once.

```vyrn
type Vec4 = Simd<Float32, 4>

let v = Vec4.of([1.0, 2.0, 3.0, 4.0])
let twice = v + v                 // each number with its partner
let small = v < Simd.splat(2.5)   // SimdMask<4>, one answer for each number
print(small.anyTrue())
let most = small.select(v, twice) // from v where small holds, from twice elsewhere
print(most.total())               // the numbers added in order
```

The size can be a parameter of a function, and so can the type:

```vyrn
fn sum<T: Num, N: UInt32>(xs: Array<T>) -> T {
    let mut all = Simd<T, N>.splat(xs[0] - xs[0])
    let mut i = 0
    while i + Int64(N) <= xs.length {
        all += Simd<T, N>.load(xs, i)
        i += Int64(N)
    }
    return all.total()
}
```

- `splat(x)` repeats one number, `of([..])` takes them all, and `load(xs, i)` and `store(xs, i, v)` move `N` elements of an array behind one bounds check.
- `v.lane(i)` reads one number and `v.replaceLane(i, x)` gives a vector with one changed. A constant `i` is one instruction. A variable `i` is checked as an array index is, and goes through memory.
- `min` and `max` take every number type. `sqrt`, `ceil`, `floor`, `trunc` and `nearest` take floats.
- Integers have `&`, `|` and `^`, and no `/`, because no target has an instruction for it.
- A comparison gives a mask, `SimdMask<N>`, read with `anyTrue()`, `allTrue()` and `lane(i)`. `m.select(a, b)` takes each number from `a` if the mask holds there, otherwise from `b`.
- `v.total()` adds the numbers in order from the first, so a float total has the bits a loop gives.

These have no instruction of their own and take a few: `*` on 8-bit integers, `<` and its siblings on `UInt64`, and `min` and `max` on 64-bit integers. `vyrn why --cost` names each one it finds, and each `lane(i)` with a variable `i`.

## Functions

```vyrn
/// Returns the area of a rectangle.
fn area(width: Int64, height: Int64) -> Int64 {
    return width * height
}
```

- Every parameter states its type, and the result type follows `->`. Nothing is inferred across a function boundary but a private function's facts: what its result holds is inferred as a summary, while an exported function states its facts in `where` clauses. A function without `->` returns `Unit`.
- `return` leaves the function. A function that returns a value must return on every path.
- A type's own functions live in an `impl T { .. }` block in the module that declares `T`, or for a type the compiler supplies the std module that declares it `intrinsic type` (`ArrayN` and `BoundedArray` have the home of `Array`). A function whose first parameter is `self` is a method, called `x.f(a)`; any other is static, called `T.f(a)`: `Int64.parse(s)`, `Point.origin()`. A generic type may write its arguments, `Row<Int64, 4>.width()`, for a function whose arguments do not fix them (`examples/typefunctions.vyrn`). Neither needs an import. `T.f(x, a)` calls a method too, and `x::T.f(a)` names the block.
- `x.f(a)` reaches only a function of `x`'s type's blocks or a member of a protocol the calling module sees, never a plain function: write `f(x, a)`. A generic receiver reaches only its bounds' members.
- Two functions of one name in the blocks of one type, an `impl T` outside the module that declares `T`, and a method named like a field of `T` are refused.
- `f<T>(..)` passes type arguments explicitly. A partial list is legal; the rest are inferred. `x.f<T>(..)` writes the parameters that the type of `x` does not give, for a function of its `impl` block and for a protocol's member, as in `dev.sort<Asc<Person, age>>(people)`. A built-in member takes none.
- An argument may have its parameter's name: `connect(host: "a", port: 80)`. Arguments with names come after those without, in any order, and run in the order they are written, as the fields of a record do. A default between two given arguments may be left out where it is a number or a `Bool`: `f(1, last: 2)`. The names are those of the declaration the call is checked against: for a protocol's member the protocol's, not the impl's. A name no parameter has, one given twice and a parameter with no argument are refused. A function value, a constructor and an annotation take no names (`site/guide/argument-names.vyrn`).
- A parameter may have a default, `fn connect(host: String, port: Int64 = 80)`, and a call may leave out its last arguments: `connect("a")`. The default is an expression of the function's own module. It runs at each call that leaves the argument out, after the arguments before it, and may read them: `path: String = "/\{port}"`. A `where` clause comes before it, `n: Int64 where value > 0 = 4`, and checks it. Every parameter after one with a default has a default, and a `modify` parameter has none. A type's own functions and std's take defaults too (`s.slice(3)`); an `extern fn`, an `intrinsic fn`, a protocol's member and an impl of one do not. A call that leaves an argument out has the clauses of the call that writes it, except that an implication or an `all(..)` in the result's clause is a fact of the caller only where each default left out is a number or a `Bool`. As a value the function takes every argument (`examples/defaults.vyrn`).
- `mut fn` declares that a function changes state. Nothing checks it; `std/web/graphql` reads it to tell a mutation from a query.

### Effects of a function

A function may state the most its body does, after the result type and its `where` clause:

```vyrn
fn dot(a: Array<Float64>, b: Array<Float64>) -> Float64 effects pure {
    let mut sum = 0.0
    for i in 0..a.length {
        sum = sum + a[i] * b[i]
    }
    return sum
}
```

The words are the ones a `fn` parameter's bound uses ([Function types](#function-types)), and `effects pure` allows none. The clause counts everything the function runs: the functions it calls, the function values it calls and the values it releases. A function that lacks `alloc` therefore allocates no heap memory anywhere below it. If the body does more, the function is refused at its declaration: `` `hot` states effects of at most `trap`, and its body also has `alloc`; `hot` calls `grown` at line 29, which allocates at line 24 via `push` ``.

- A function without the clause has the effects its body has, and nothing is checked.
- A call of a `fn` parameter with no bound of its own counts what every function of that type in the program does. So `fn f(g: fn(Int64) -> Int64, n: Int64) -> Int64 effects trap { return g(n) }` is accepted in one program and refused in another. A bound on `g`, `g: fn(Int64) -> Int64 effects trap`, makes the clause hold in every program, and each call of `f` is then checked against it. A library should state the bound.
- A generic function is checked at each type the program uses it with, and the first type that does more is reported.
- A failed check, such as an index out of bounds, is no effect. `unbounded` is the effect of a loop with no bound and of recursion. `device` is the effect of work that a GPU does if the program has one, otherwise the CPU. `lane` is the effect of reading or writing what a device holds, as `a[i]` and `a[i] = x` of a `DeviceArray` do. Only a function given to a parameter whose bound has `lane`, as `fill`'s has, and a turn of an `await parallel` loop may have it: `main`, a `test`, an `export extern fn` and the first value of module state may not.
- A method, an `export extern fn` and a protocol's member take the clause too. An `extern fn` of the host does not, and one of a library takes `effects waits` alone (C libraries, below).
- A protocol's member with the clause, `fn score(self) -> Int64 effects pure`, limits the member of every impl. An impl needs no clause of its own, and one it writes may allow less, never more. An impl that does more is refused at its own function: `` `Places.place` has effects of at most `alloc`, `trap`, `unbounded` in every impl, and `Loud.place` also has `write-output` ``.
- A default argument runs at the call, so its effects are the caller's.
- The clause is a limit on the body, not a promise a caller reads: a call, and a function value made from the function, have the effects the body has, also where the clause allows more.

### Capabilities

A parameter states what the function does with its argument.

| Word | Meaning |
|---|---|
| `read` (the default) | Observes the value. The caller keeps it. |
| `modify` | Changes it in place. The argument must be a `mut` binding, or a field or an element of one (`up(p.pos)`, `up(xs[i])`, `xs[i].grow(2)`), and the change is visible to the caller. |
| `consume` | Takes ownership. The caller may not name the value again. |

```vyrn
fn addSeat(t: modify Ticket) {
    t.seats = t.seats + 1
}
fn redeem(t: consume Ticket) -> Int64 {
    return t.id
}
```

- A method receiver takes the same words: `read self` (a bare `self`), `modify self`, `consume self`.
- Using a consumed value is refused, naming the line that took it.
- A `modify` or `consume` argument is exclusive: another argument of the same call that names it or an overlapping path is refused, because the callee could write or free it before it reads the other argument. Paths compare field by field: `f(p.a, p.b)` is accepted; `f(p, p.a)` and `f(p.a, p.a.b)` are refused. All elements of an array are one path, so `f(xs[0], xs[1])` is refused too. Module state given as `modify`, whole or a part of it, is exclusive for the whole call: with `let mut g`, `f(g)` is refused where `f`, or anything it runs, reads or stores into `g` by its name.
- An index in a `modify` argument runs once, before the call, and is checked as in `xs[i] = v`. An element of a user type is the place its `atSet` gives. An entry of a map is no place, because the key may be missing: pass `m.getOrInsert(k, d)`, or change a copy and store it with `m[k] = v`. Neither is a byte of a `String`.
- The words are erased before the program runs.

`consume place` in an expression moves a value out of a binding or a field chain; the place is dead afterwards. `drop x` releases a value and ends the binding. `region { .. }` frees every allocation made inside it at its closing brace; storing a heap value made inside into a binding that outlives the region is refused. `region in a { .. }` takes every allocation made inside it from the allocator `a`, a value of a type that implements `std/allocators`' `Places`. In `region in a { .. } else { .. }` the `else` runs if the allocator has no room for a block, and finds every name from outside as it was before the region; the region may then assign an outside name, but not change one that owns heap in place, read it after that, pass one as a `modify` argument, move one, jump out, or have an effect other than allocating, trapping, looping and reading. [memory.md](memory.md) states when the compiler releases each value.

### Lambdas and closures

A lambda is `x -> expr`, `(a, b) -> expr`, `() -> expr`, or `x -> { statements }` with `return`. A parameter's type is written, `(x: Int64) -> x + 1`, or comes from the `fn` type expected where the lambda stands. With every parameter typed the lambda needs no expected type: `let inc = (x: Int64) -> x + 1`.

- A lambda that reads an outer local captures a copy of it, taken where the lambda is evaluated. A later assignment to the local does not change the capture.
- Where the body reads nothing of a record but fields that own no heap (`book.id`, `book.name.byteLength`), it captures those fields and not the record. So a closure that outlives the call may read `book.id` of a parameter or a loop variable, which only lend the record ([capture_field.vyrn](../examples/capture_field.vyrn)). A `String` field owns heap: copy it into a binding first.
- The body gives the return type where none is expected, as in the binding above or for the `U` of `xs.map(f)`. The `return`s of a block join as the arms of a `match` do.
- A written type is the expected one, or the lambda is refused: it converts nothing.
- A function's name is a value too, as in `xs.map(twice)`. A generic function takes its types from the `fn` type expected there, so it is the lambda `x -> twice(x)`: `let f: fn(Int64) -> Int64 = twice` is accepted, and `let f = twice` is refused. A function with a `modify`, a `consume` or a `fn`-typed parameter, or a parameter with a `where` clause, is no such value if it is generic.
- Module state is not captured: a lambda reads it live.
- A `fn`-typed parameter is resolved per call site at compile time, and so is one that a lambda captures where the lambda is passed on: `each(n, i -> f(f(i)))` in a function that takes `f` calls `f` directly and makes no function value. A function that passes itself a lambda over its own parameter makes a value of it after the first turn. A stored function value becomes one tagged value per signature, with one case per lambda, so every call is a direct call and no function pointer exists at run time.

```vyrn
let evens = nums.filter(x -> x % 2 == 0)
let total = nums.fold(0, (acc, x) -> acc + x)
```

## Control flow

- `if cond { .. } else if cond { .. } else { .. }` is a statement. In an expression position each branch is one expression in braces and `else` is required: `let t = if n > 9 { "big" } else { "small" }`. Only the taken branch runs.
- `while cond { .. }` loops. `for x in xs { .. }` iterates an array, a stream, a map's `keys()`, a String or a type with `impl Iterate`. A String yields its UTF-8 bytes, each an `Int64`, not its characters: `for b in "hi"` visits 104 and 105.
- `for i in a..b { .. }` counts from `a` to the value before `b`: `for i in 0..xs.length` visits each index of `xs`. The two ends are integers of one type, which is `i`'s, and a literal end takes the other's. Ends of a refined type give `i` its base, because a value between two of them may break the rule. Each end is read once, `a` first, so the loop keeps its end where the body changes `xs`. Where `b` is not above `a` the body never runs. The compiler knows `a <= i` and `i < b` in the body, so `xs[i]` runs no check while `xs` keeps its length. `a..b` stands only in a `for` and in a [bounded quantifier](#refinement-types).
- `break` and `continue` act on the innermost loop. They are unlabeled, and outside a loop they are refused.
- There is no `loop` keyword; write `while true`.

## Pattern matching

`match` covers every case of a union. A missing case is refused by name, so adding a record to the union lists every site that must answer for it.

```vyrn
let text = match s {
    Circle(r) => "circle of radius \{r}",
    Rect(w, h) => "rect \{w} by \{h}",
    Point => "a point",
}
```

- A pattern is a case's name with one pattern per field it stores. A field's pattern is a binder, `_`, or another case, as in `Some(Circle(r))`. A lone name on a field binds it, unless it starts with a capital letter: then it is a record with no field, as in `Some(Red)`. A record spelled in lower case takes parentheses there, `Some(red())`, and a binder that spells a case of the field's own union is refused.
- A pattern may name the fields it reads: `P { name, at: Some(n) }` binds `name` and matches `at`. The fields it leaves out are any value. A field it names twice, one the record does not have and one whose type is a single literal are refused. `Some`, `Ok` and `Err` take the form `Some(x)` alone.
- A record is matched as a union of itself alone, so one arm covers it: `match p { P { n: 0 } => "zero", P { name } => name }`. A pattern binds no private field of another module's record.
- A literal is a pattern for the value it spells, on an integer, a `Bool` or a `String`, alone or in a payload: `0 =>`, `'a' | 'b' =>`, `"GET" | "HEAD" =>`, `Some(true) =>`. A byte literal is the integer it spells, so it stands on any integer type. A literal the type never holds is refused. A float and an array have no literal patterns.
- A range is a pattern for the integers between its ends, alone or in a payload: `'0'..='9' =>` takes `'9'` too, and `0..10 =>` leaves `10` out. Each end is an integer or a byte literal. Ranges may share a part, and the first arm that takes the value runs. A range that ends before it starts, and one whose values the arms above take, are refused.
- Where the values of a type can be listed, each has an arm: a `Bool`, and a type whose rule names its values, such as `type Method = "GET" | "POST"`. A missing one is refused by its value: `` `match` is missing `"POST"` ``. Any other integer or `String` ends in an arm `_`, which takes every value the arms above leave. Ranges that together hold every integer of the type, within the bounds its rule states, need no `_`, and a missing part is named: `` `match` is missing `128..=199` ``.
- A literal arm is the branch of an `if` that compares: in `0 | 3 => xs[n]` a proof knows that `n` is 0 or 3, and after it `_` knows that `n` is neither. In `0..8 => xs[n]` it knows both bounds. In the logic, `true` and `false` are the only literal patterns, because the others spell no constructor.
- `|` separates alternatives, at any depth: `Some(Red | Green) => .., Some(Blue) | None => ..`. Each side binds the same names, to the same types. The body is compiled once per alternative, so a long body belongs in a function. Alternatives in several payloads multiply, and the patterns of one `match` may stand for at most 1024 cases, counted before any is compiled.
- Arms are tried in order. An arm that no value reaches is refused, and so is a `match` that misses a value: `` `match` is missing variant `Two(Green, Red)` ``.
- `_` and a binder take the payload of an arm, never a variant the `match` leaves out. So after `Some(Red) => ..`, an arm `Some(_) => ..` is refused, and `Some(Green | Blue) => ..` is written instead.
- `match` is an expression, and its arms unify to one type, or to a union of refinement types ([Refinement types](#refinement-types)). An arm that calls `panic` has type `Never` and fits any arm type.
- In statement position an arm may be a block: `Wide(a, b) => { .. }`. A block arm yields no value.
- `match consume s { .. }` moves the payloads out of `s`, those of nested patterns too.

`if let` tests one pattern, which may nest and hold alternatives, and its `else` runs for every other value. `while let` loops while the pattern matches, and evaluates its scrutinee once per turn.

```vyrn
import { print } from "std/io"

if let Some(at) = indexOf(haystack, needle) {
    print("found at \{at}")
} else {
    print("absent")
}
while let Some(v) = next() {
    print(v)
}
```

A `let` with a pattern binds the payloads for the rest of the block. Its `else` runs when the value does not match, and must leave the block: with `return`, `break`, `continue` or a call that never returns.

```vyrn
fn widthOf(o: Option<Shape>) -> Int64 {
    let Some(Rect(w, _)) = o else { return 0 }
    return w
}
```

With no `else` the `let` traps: `let Tagged(tag, n) = entry` stops with ``let `Tagged(..)` did not match (file:line)`` on another variant. The binders borrow the payload the value still owns. A `let` pattern binds something, or has an `else`, and holds no `|`.

A tuple's pattern is its parts in parentheses, `(a, b)`, and stands wherever a pattern does. `match (x, y) { .. }` tells two values apart at once and builds no tuple: it reads `x` and `y` as a `match` on each alone does.

```vyrn
fn area(pair: (Shape, Shape)) -> Int64 {
    return match pair {
        (Circle(a), Circle(b)) => a + b,
        (Circle(a), Square(b)) => a * b,
        (Square(a), _) => a,
    }
}
```

A `for` and a lambda's parameter take such a pattern, or a record's: `for (key, n) in entries`, `for User { name } in users`, `entries.map(((key, n)) -> key)`. One that a value may not match is refused there. `(a, b) -> ..` is a lambda of two parameters, so a pattern has parentheses of its own, and a lambda of two parameters where one tuple is passed is refused with that advice. A pattern binds a name once.

A record always matches its own name, so a `let` takes it apart. The binders read a place's fields, as `p.name` does, and take those of a value nothing else holds, a call's result or `consume p`. What the pattern leaves out is freed.

```vyrn
type User = { name: String, age: Int64 }

fn nameOf(u: consume User) -> String {
    let User { name } = consume u
    return name
}
```

## Failure

- `expr?` resolves through `Fallible`: it yields the operand's success payload, or returns its failure from the enclosing function. The function's result type implements `Fallible` too, with a `Failure` the operand's is assignable to, and its `fail` builds the returned value. The failure itself is never converted.
- `Option` and `Result` implement `Fallible` in `std/option` and `std/result`: `Some` and `Ok` succeed, `None` fails with `Unit` and `Err(e)` with `e`. So `?` on a `Result<T, E>` in a function that returns `Result<U, E>` returns its `Err`. The function may also return a wider failure, such as a union that `E` is one case of, and then the `Err` holds `e` as that type. A `?` on an `Option` in a function that returns `Result` is refused. A `Unit` failure has no value to hand on, so it goes only into a result whose failing variant carries nothing.
- A call whose failure nothing reads is refused. A statement or a `match` arm used as one that yields a `Result`, or a value of any type whose `Fallible` failure is not `Unit`, is written with `?`, matched, or bound to `_` to say it is ignored: `let _ = removeFile(tmp)`. An `Option` carries no failure, so `m.remove(k)` stands alone.
- `a ?? b` yields `a`'s success payload, or `b`. It works on `Option` and `Result`, and `b` may be `panic(..)`.
- `panic(msg)`, imported from `std/assert`, ends the program with `error: msg (file:line)` on standard error and exit code 1. It is for a case that cannot happen. Nothing unwinds and nothing catches a panic.
- A trap (an index out of range, a division by zero, a failed validation) ends the program with `error: <reason>` on standard error and exit code 1. Every engine prints the same bytes.
- Recursion has no fixed limit. A recursion that outgrows the stack traps `call stack exhausted`; the depth at which that happens depends on the engine and on the frames.
- `Validation<T> = Valid<T> | Invalid` reports every problem at once: `Valid` holds the `value` and `Invalid` its `issues`. An `Issue` is `{ path, rule, values, text }`: `rule` is the id of the rule that failed, such as `SignUp.age.adult`, and `values` its numbers under the names `schemaOf` has for them, `["min": 18]`. The text is made where it is shown, in the reader's language. `issue.message()` is an English text for a log, and `text` holds the words of a program that writes its own issue (`issue` of `std/validation`). `fromJson` and `std/cli` answer in this form.
- Every module names the prelude's types, such as `Valid`, `Issue` and `Value`, without an import. A module that declares or imports a type of one of those names means that type by it, and every other module still means the prelude's. The generation types `Code`, `Name`, `Token`, `VyrnNode` and `AnnotationInfo` follow the same rule. A type may also share a prelude protocol's name: a bound `<T: Num>` still means the protocol, unless the type is a constant's kind, as `type Num = UInt32 where value >= 1` is. A name the type grammar spells, such as `Float64` or `Task`, is no name to declare. A `match` arm `Valid(x)` still reads a `Validation`, unless some union has the module's own `Valid` as a case: then the arm means that case, and a `Validation` is matched in another module.

```vyrn
fn quadrupled(text: String) -> Result<Int64, String> {
    let twice = doubled(text)?
    return Ok(twice * 2)
}
```

## Generics and protocols

A type parameter is written after the name, and inferred at each call. Every use compiles to one specialized function per concrete type, so a generic costs nothing at run time.

```vyrn
fn pick<T>(cond: Bool, a: T, b: T) -> T {
    if cond { return a.copy() }
    return b.copy()
}
```

A parameter bounded by an integer type is a constant: `fn size<T, N: UInt32>(xs: SmallArray<T, N>) -> Int64`, `type Ring<T, N: UInt32> = { items: SmallArray<T, N>, head: Int64 }`. A call infers it from an argument's type where it stands alone in a slot, then from the expected type, then from its default, or takes it written, `make<8>()`. A default trails: `type Pool<T, N: UInt32 = 64>`, so `Pool<String>` is `Pool<String, 64>`, and a parameter without one after one with one is refused.

A type parameter may have a default too: a type, which may name the parameters before it.

```vyrn
type Metres = {}
type Length<U = Metres> = { n: Int64 }

impl<U> Length<U> {
    fn of(n: Int64) -> Length<U> { .. }
}

fn show(l: Length) { .. }             // Length<Metres>
let a = Length.of(3)                  // Length<Metres>
let b = Length.of<Feet>(3)            // Length<Feet>
let c: Length<Feet> = Length.of(3)    // Length<Feet>
```

- A type written without the argument takes the default. A call of a member takes it if no argument, expected type or written argument fixes the parameter.
- A record written by its fields takes no default. The compiler asks for the type: `let l: Length = Length { n: 3 }`.
- The default satisfies the parameter's bounds: `type Sorted<T: Ord = fn() -> Int64>` is refused. A default that leaves out its own declaration's argument, `type Node<T = Node>`, is refused.

A constant argument is arithmetic over literals, const parameters and module `let`s that fold to an integer (`let SIZE: UInt32 = 8`, never a `let mut`), a parameter of the same name shadowing the `let`: `+`, `-`, `*`, `/` and `%` as on integers, `min(..)` and `max(..)`, with parentheses: `fn grow<T, N: UInt32>(xs: SmallArray<T, N>) -> SmallArray<T, N + 1>`. Its parameters share one integer type, and a type never reads a fact: two constants are equal when their polynomials are (`2 * (N + 1)` is `2 * N + 2`), and `(2 * N) / 2` is not `N`. Arithmetic solves no parameter, so a parameter that appears only under it is written at the call. A result outside the parameter's range, or a division by zero, refuses the instance at the call that builds it.

A type may limit its parameters with a `where` after its fields:

```vyrn
type Packet<T, N: UInt32> = { items: Array<T, N>, count: Int64 }
    where sizeOf<T>() * N <= 1024 && count >= 0
```

- `Packet<Float64, 200>` is refused where it is written: `sizeOf<T>() * N` is 1600. In a generic function the call that gives the size is refused. A limit also holds inside another type: with a field `p: Packet<Float64, N>`, `Outer<200>` is refused.
- `sizeOf<T>()` is the number of bytes one `T` takes in an array or a record: 4 for `Float32`, 1 for `Bool`, and 4 for a `String`, whose text is elsewhere. It stands only in such a `where`.
- A part of the `where` that names only parameters limits them, and is decided when the program is compiled. A part that names a field, as `count >= 0`, is a rule of the value. `&&` joins the parts, and one part cannot name both. The numbers of a limit do not wrap.
- `Simd`, `Int` and `UInt` state their sizes this way in std. An alias takes no such `where`; the type it names does.

A literal outside the bound's range is refused, a type where a constant belongs is refused and so is a constant where a type belongs, and each instance a constant builds is checked as if written: `make<1100>()` of a `SmallArray<Int64, N>` is refused as a local `SmallArray<Int64, 1100>` is, because no frame holds it. A body reads `N` as an `Int64` value, `while i < N`. Where no type of the function names `N`, one body serves every constant and the call passes `N` as a hidden argument; otherwise each instance reads its constant.

A parameter bounded by `Bool` or by a union of records with no fields is a constant of that kind: `type Codec<E: Endian>`, `fn pick<B: Bool>(..)`, written `Codec<Big>` and `pick<true>(..)`. Such a constant takes no arithmetic, and an integer in its slot is refused. A body reads a `Bool` parameter as a `Bool` and a variant parameter as its variant, `match E { .. }`. A type declaration's `Bool` or variant parameter may take a default of its kind, `type Flag<T, B: Bool = false>` or `type Codec<T, E: Endian = Big>`.

A refined integer type is a kind too, in a function's, a declaration's or an impl's binder: with `type Positive = UInt32 where value >= 1`, `type Pool<T, N: Positive>` takes `UInt32` constants that satisfy the clause. A type declaration's refined parameter may take a default, `N: Positive = 4`. Each instance's constant is checked against it at compile time, so `Pool<String, 0>` is refused, and so is a constant whose clause the compiler cannot evaluate. A generic body assumes the clause of `N`, so `let mut k = N` starts a loop whose invariant is `k >= 1`.

A bound limits a parameter: `<T: Ord>`, `<T: Show + Eq>`. `Eq` (`==`), `Ord` (comparisons) and one protocol for each other operator are prelude protocols, and `Num` (arithmetic) is those a number has. A protocol may require others, written after a colon: `protocol Ord: Eq`, `protocol Num: Ord + Add + Sub + Mul + Div + Neg`, `protocol Pretty: Show + Eq`. An impl of it needs an impl of each protocol it requires, and a bound on it grants their members too, so `<T: Num>` may compare and test equality. `std/types/builtins` implements `Eq` for every scalar, `Ord` for every number and `String`, which orders by its bytes, and `Num` for every number. Any protocol is also a bound. A type declaration's parameter takes one too: `type Set<K: Hashable> = { items: Map<K, Bool> }`, and each use of the name shows it, so `Set<Float64>` is refused, and so is `Set<T>` where `T` has no such bound. A protocol may also state theorems, which each impl proves of its type by the theorem's name alone: `protocol Combine { fn combine(self, other: Self) -> Self  theorem assoc(a: Self, b: Self, c: Self) where a.combine(b).combine(c) == a.combine(b.combine(c)) }`, and `impl Combine for Nat { .. theorem assoc { simp(Nat.combine) ring } }`. The proof is the theorem `Nat.assoc`, its statement the protocol's with `Self` the impl's type; an impl that leaves one out, or proves one its protocol does not state, is refused (`compiler/vyrn-cli/tests/check/a_protocol_states_a_theorem_each_impl_proves.vyrn`). std/logic/lawful-equality's `LawfulEq: Eq` states that `==` is equality, `a.eq(a) == true` and `a.eq(b) == true ==> a == b`, and proves it for `Nat`, `Int` and every run-time integer width, which the logic reads as its value, an `Int` (`compiler/vyrn-cli/tests/check/a_run_time_integers_eq_is_lawful.vyrn`). A type with a `LawfulEq` impl has its `==` decided in the logic by its `eq`, so a theorem may branch on `a == b` of a record key whose impl proves the laws (`a_record_key_proves_its_eq_lawful.vyrn`). `Float64` has no meaning in the logic, since `NaN == NaN` is false, so no `==` that reads one is proved lawful. An impl that only proves theorems dispatches nothing, so it may name any type the logic reads, a sized integer included.

A protocol names methods. `impl P for T` provides them for one type, a built-in type included.

```vyrn
protocol Pretty {
    fn pretty(self) -> String
}
impl Pretty for Bool {
    fn pretty(self) -> String {
        return if self { "yes" } else { "no" }
    }
}
fn label<T: Pretty>(x: T) -> String {
    return "[" + x.pretty() + "]"
}
```

- Dispatch is static: the compiler picks the implementation per concrete type. There is no table lookup at run time.
- An impl must provide every method with the protocol's signature. It may demand less of an argument than the protocol does, never more: `read self` where the protocol says `consume self` is accepted, because a generic body is judged per instance. A projection and `Owned.release` match their capabilities exactly. A missing method, an extra method or a stronger demand is refused. A helper that is not a protocol member goes in an `impl T` block.
- Dispatch keys on the type constructor, so a protocol has at most one impl per constructor: `impl Show for Option<Int64>` beside `impl<T> Show for Option<T>` is refused.
- A record dispatches by its static type, so a value assigned into a slot of another record type with the same shape uses that type's impl.
- A protocol method and a function of one name do not clash. `x.m()` is the method and `m(x)` the function, at a built-in type too: `xs.size()` is `Iterate`'s where the program declares a `size`. The members the language gives a type follow the same rule: `xs.push(v)` and `ages.remove(k)` stay theirs in a file that declares a `push` or imports a `remove`. In a generic the bound answers `x.m()` in every instance. A dot call reaches a protocol member only where the module declares or imports the protocol, or one that requires it, or the protocol is in the prelude, such as `Show`, or bounds the receiver.
- Where two protocols the receiver implements, or two of its bounds, declare one method name, `x.m()` is refused as ambiguous. `x::P.m(args)` calls `m` as protocol `P` declares it, on receiver `x`: `P` is named as an impl head names it, declared or imported flat, and `x`'s type implements `P` by an impl or a bound. The form is allowed where `x.m()` is not ambiguous, and means the same call. `x::P` alone is no value.
- `impl<T> P for Box<T>` is a generic impl, specialized per instantiation.
- An associated type of a protocol may have a default, `type Output = Self`, which holds in an impl that neither writes the type nor has a member that fixes another, and for a type parameter bounded by the protocol: `x * x` of a `T: Mul` is a `T`.
- A bound may fix its protocol's associated types: `fn scale<V: Mul<Other = K, Output = V>, K>(v: V, k: K) -> V { return v * k }` scales any `V` by its own `K`. One the bound leaves out is its default. A bound fixes a type of any protocol, a program's own included, by the name the protocol declares, and the same name in a protocol it requires: `V: AddAssign<Other = K>` grants `Add<Other = K>`. The argument's impl must fix each type to the same one; a caller's own parameter must carry a bound that does. A parameter only a bound names is solved from that impl: `fn first<S: Source<Item = T>, T>(s: S) -> T`. Two bounds of one protocol are told apart by the operand (`examples/twotypes.vyrn`). A theorem takes no member and no law from such a bound.
- A type may have several impls of one protocol whose members take different operands: `impl Mul for Mat` with `fn mul(self, other: Mat) -> Mat` and another with `fn mul(self, v: Vec3) -> Vec3`. The operand's type picks the impl, in `m * v` and in `m.mul(v)`. A literal whose own type no impl takes picks the one operand type that holds it: `x * 300` runs the impl by `Int32` beside one by `UInt8`. Where two hold it, as both hold `2`, the call is refused and names them, whichever order they are written in. Two impls that take one operand type, and an impl whose operand is a type parameter beside another, are refused. A projection has one impl per type.
- A protocol may declare an associated type, `type Output`, that each impl fixes: `type Output = Int64`. A method signature names it, and an impl whose member names it fixes it by that member: `fn success(self) -> Int64` fixes `Output` to `Int64`. An impl fixes it once: a member that names it with another type than the `type` line or an earlier member is refused (`compiler/vyrn-cli/tests/check/a_member_holds_the_associated_type_its_impl_binds.vyrn`, `an_impl_fixes_an_associated_type_once.vyrn`).
- An associated type may be a constant of an integer type, `type Size: UInt32`, which a signature uses as a size: `fn middle(self) -> Array<Number, Size>`. An impl fixes it by a member or by `type Size = 2`, and a bound fixes it or reads it by a name: `fn size<S: Shape<Size = N>, N: UInt32>(s: S) -> Int64 { return Int64(N) }` (`examples/protocolsizes.vyrn`).
- A protocol may declare an associated constant, `let SIZE: Int64`, and each impl binds it with a value: `let SIZE: Int64 = 16`. The value folds at compile time to an integer that fits the type the protocol declares, which is an integer type. An impl that leaves one unbound, or binds one the protocol does not declare, is refused.
- A function with a parameter `B: Block` may write `B.SIZE` as a type's constant argument: `fn pad<B: Block>(b: B) -> SmallArray<UInt8, B.SIZE>`. A call takes the value the impl of `B`'s solution binds, and the instance it builds is checked as a written `SmallArray<UInt8, 16>` is. `B.SIZE` is a constant like `N`, so `SmallArray<UInt8, B.SIZE + 1>` is written as `SmallArray<UInt8, N + 1>` is. A body reads `B.SIZE` as an `Int64` value, as it reads `N`. A caller with its own parameter `C: Block` satisfies the bound and passes `C.SIZE` on: `fn outer<C: Block>(c: C)` may call `pad(c)` and name `SmallArray<UInt8, C.SIZE>`.
- A refinement type's home may implement a protocol for it. Dispatch is static, by the type the checker gives the value, so a `Port` renders by its own `impl Show` and an `Int64` by `Int64`'s.
- A type with no impl of its own answers a protocol by its base's impl: with `impl Label for String`, a `type Tone = String where value =~ "soft|solid"` takes `t.label()` and fits `<T: Label>`. The base's impl serves a refinement type through a bound only where the type's rule survives the call: a protocol with a `modify` member, or one that names `Self` inside another type, such as `-> Option<Self>`, needs an impl for the refinement type itself. A result that is `Self` is checked against the rule.
- A bare `Self` in a protocol member is the implementing type, and each impl writes its own type there: `protocol Make { fn make(n: Int64) -> Self }`. A member with no receiver is static: `Box.make(3)` calls the one `impl Make for Box` declares, as `T.f(..)` calls a function of `impl T`. `Self` anywhere else is refused.
- A generic body calls a static member through a bound: with `T: Make`, `T.make(3)` is typed by the protocol's signature with `Self` as `T`, and each instance calls the impl member of its type, as `x.size()` dispatches on `x`. A type parameter with no bound that declares the member is refused.
- A protocol member may carry a `where` clause over `value`, `self` and its parameters. Every impl member is held to it as its own result clause, in its own parameter names: a body proves it or keeps it as a run-time check, which `vyrn why --cost` lists. An `intrinsic` impl member's clause is a postulate. A caller of the member reads the clause.

A constructor protocol abstracts over a type constructor with one hole. A protocol is a constructor protocol where a member writes `Self<..>`. Each member then types its receiver `self: Self<A>` or has none, and a member that does neither is refused. A member may bind its own type parameters, `fn map<A, B>`, which stay in scope until it closes.

```vyrn
protocol Mappable { fn map<A, B>(consume self: Self<A>, f: fn(A) -> B) -> Self<B> }
protocol Pointed { fn wrap<A>(x: consume A) -> Self<A> }
impl Mappable for Option<_> {
    fn map<A, B>(consume self: Option<A>, f: fn(A) -> B) -> Option<B> {
        return match self { None => None, Some(x) => Some(f(x)) }
    }
}
impl<E> Mappable for Result<_, E> { .. }
fn double<F<_>: Mappable>(xs: consume F<Int64>) -> F<Int64> { return xs.map(x -> x * 2) }
fn one<F<_>: Pointed>(x: Int64) -> F<Int64> { return F.wrap(x) }
```

- An impl head names its constructor with exactly one `_`: `Option<_>`, `Result<_, E>`. A bare `impl Mappable for Tree` is refused with the fix `Tree<_>`, and a head with no hole or two is refused.
- A constructor parameter is written `F<_>` and needs a constructor protocol bound. `F<A>` applies it to exactly one type; `F` alone or `F<A, B>` is refused.
- A call infers `F` from an argument's type: `double(Some(4))` binds `F` to `Option<_>`, by the hole the type's impl names. An argument that applies no constructor, such as a record shape, is refused; annotate it.
- `F.wrap(x)` calls a static member of `F`'s bound. Each instance calls the impl member of its constructor, as `xs.map(..)` does.
- `Tree.wrap(x)` calls the static member of the one impl of `Tree` that supplies it. Where two protocols implemented for `Tree` both supply one, the call is refused as ambiguous.
- An argument's hole is the one the impl of `F`'s bound writes: with `impl Mappable for Pair<_, R>` and `impl MapRight for Pair<L, _>`, `Mappable` maps the left side and `MapRight` the right.
- `F<_>: Mappable + Zip` names every protocol a body needs; one protocol does not imply another.
- The prelude declares six constructor protocols, so every `xs.map(f)` resolves without an import: `Mappable` (`map`), `Filterable` (`filter`), `Foldable` (`fold`), `Zip` (`wrap`, `zipWith`), `Chain` (`andThen`) and `Traverse` (`traverse<G<_>: Zip, A, B>`, which maps into `G` and turns the result inside out). std implements them for `Array`, `BoundedArray`, `SmallArray`, `Map`, `Stream`, `Option`, `Result` and `Validation` (`docs/std.md` lists which). `Validation` is `Zip` and not `Chain`, so `fields.traverse(parseField)` into it gathers every `Issue`.
- An array literal is the growable array where it stands as a receiver or against an unsolved constructor: `[1, 2].map(f)` and `double([1, 2])` bind `Array<_>`. A bound inline array implements none of these protocols, as it has no `Array` method.

The compiler knows these protocol names, and a program implements them without declaring or importing them. The prelude declares each of them, so an impl of one is checked as an impl of any declared protocol is; a program's own declaration of the name replaces the prelude's. Their members name associated types, so each impl's members fix its own key, element and copy types.

An impl of `MustUse`, `Owned` or `Copy` is declared in the module that declares its type, so no program changes how another module's code treats it. A program declares none for a built-in type. `std/types/builtins` states what the built-in types can do, as impls whose members are `intrinsic fn`: `Show` for every scalar, `Copy` for `String`, `Array<T>` and `Map`, `Index` for `String`, every array (`Array<T>`, `Array<T, N>`, `BoundedArray<T, N>`) and `Map`, `IndexStore` for the arrays and `Map`, `Iterate` for `String`, the arrays and `Map`, `Length` for the arrays and `Map`, `Contains` for `Map`, `Add`, `Sub`, `Mul`, `Div`, `Neg` and `FromNat` for the numbers, `Rem` and the bitwise operators for the integers, and `Add` and `Bytes` for `String`. `impl P for T` lives in the package that declares `P` or the one that declares `T`; std is one package. Where a member takes an operand, the package that declares the operand's type may hold the impl too, so `impl Mul for Float64` with `fn mul(self, v: Vec3) -> Vec3` lives beside `Vec3` and gives `2.0 * v`. So a program's impl of a prelude protocol for a built-in type is refused, whatever std states for it. Wrap a foreign type in a record to implement a foreign protocol for it. Only std declares an `intrinsic fn` member.

| Protocol | Members | Effect |
|---|---|---|
| `Show` | `fn toString(self) -> String` | Renders the type in `print`, `toString()` and interpolation. A scalar renders as the language renders it. |
| `Copy` | `fn copy(self) -> Self where value == self` | Says what `x.copy()` is, and what a copy of any value that holds one calls for it. The built-in copy holds the clause, so it holds every fact its receiver holds; an impl is checked against the signature only. `T: Copy` holds for every type `x.copy()` takes, with no impl: a scalar, a record, a function value. A type that holds a release with no `impl Copy` does not meet it. |
| `Owned` | `fn release(consume self)` | Runs when a value of the type is released. The end of its body releases the parts it did not take. |
| `MustUse` | none | A value must be disposed of by name, as a `Stream` must. |
| `Index` | `fn at(read self, k: Key) -> read Item` | `x[k]` on a user type. Any other projection may sit beside `at`. |
| `IndexStore` | `fn atSet(modify self, k: Key) -> modify Item` | `x[k] = v` on a user type. |
| `Iterate` | `fn size(self) -> Int64`, `fn nth(read self, i: Int64) -> read Item` | `for x in c` on a user type. |
| `Eq` | `fn eq(self, other: Self) -> Bool` | `a == b` and `a != b` on a user type, which has no other equality. |
| `Ord` | `fn less(self, other: Self) -> Bool` | `a < b` on a user type; `a > b` is `b < a`, `a <= b` is `!(b < a)` and `a >= b` is `!(a < b)`. |
| `Add` | `type Other = Self`, `type Output = Self`, `fn add(self, other: Other) -> Output` | `a + b` on a user type, whose member states the operand and the result, and on a parameter bounded by it, where both are the parameter. `std/types/builtins` implements it for `String`, as concatenation, and for the numbers, whose `+` is the machine's. |
| `Sub` | `type Other = Self`, `type Output = Self`, `fn sub(self, other: Other) -> Output` | `a - b`, as `Add` is `a + b`. `std/types/builtins` implements it for the numbers. |
| `Mul` | `type Other = Self`, `type Output = Self`, `fn mul(self, other: Other) -> Output` | `a * b`, as `Add` is `a + b`. `std/types/builtins` implements it for the numbers. |
| `Div` | `type Other = Self`, `type Output = Self`, `fn div(self, other: Other) -> Output` | `a / b`, as `Add` is `a + b`. `std/types/builtins` implements it for the numbers. |
| `Rem` | `type Other = Self`, `type Output = Self`, `fn rem(self, other: Other) -> Output` | `a % b`, as `Add` is `a + b`. `std/types/builtins` implements it for the integers. |
| `Neg` | `type Output = Self`, `fn neg(self) -> Output` | `-a`. `std/types/builtins` implements it for the numbers. |
| `BitAnd`, `BitOr`, `BitXor` | `type Other = Self`, `type Output = Self`, `fn bitAnd(self, other: Other) -> Output`, `bitOr`, `bitXor` | `a & b`, `a \| b` and `a ^ b`, as `Add` is `a + b`. `std/types/builtins` implements them for the integers. |
| `Shl`, `Shr` | `type Other = Self`, `type Output = Self`, `fn shl(self, other: Other) -> Output`, `shr` | `a << b` and `a >> b`, as `Add` is `a + b`. `std/types/builtins` implements them for the integers. |
| `BitNot` | `type Output = Self`, `fn bitNot(self) -> Output` | `~a`. `std/types/builtins` implements it for the integers. |
| `AddAssign`, `SubAssign`, `MulAssign`, `DivAssign`, `RemAssign`, `BitAndAssign`, `BitOrAssign`, `BitXorAssign`, `ShlAssign`, `ShrAssign` | `type Other = Self`, `fn addAssign(modify self, other: Other)`, `subAssign` and so on; each requires its operator's protocol | The operator in place, optional. The compiler calls it instead of `add` where nothing reads the left operand again: a temporary, as `a + b` is in `a + b + c`, and `total` in `total = total + x`, where `x` does not read `total`. An operand with a name keeps its value everywhere else, and a `region` calls `add`. It must answer what `add` does (`examples/inplace.vyrn`). |
| `NegAssign`, `BitNotAssign` | `fn negAssign(modify self)`, `bitNotAssign` | `-a` and `~a` in place, on a temporary. |
| `FromString` | `fn fromString(s: consume String) -> Self` | A string literal where a type that implements it is expected: an annotated `let`, an argument, a return value, a record field, an element. `let n: Name = "x"` is `Name.fromString("x")`, which owns the literal. A literal expected as a type parameter `T: FromString` is a `T`, and each instance calls its own impl member, as `T.fromString("x")` does. An operand of `+`, an interpolated literal and a literal typed by nothing stay `String`. A member whose body is `return s` builds nothing, so its literal costs no call: `std/strings` implements it so for `String`. |
| `FromItems` | `type Item`, `fn fromItems<N: UInt32>(items: consume Array<Item, N>) -> Self` | An array literal where a type that implements it is expected. `let s: Set<Int64> = [1, 2]` calls `Set`'s `fromItems` with an inline array, which allocates nothing, and each element is expected to be an `Item`. `std/collections/set` implements it for `Set`. An array type builds its literals itself. |
| `FromArray` | `type Items`, `fn fromArray(items: consume Items) -> Self` | An array literal where a type that takes one length is expected: with `type Items = Array<T, N>` for a `Vec<T, N>`, `let p: Vec2 = [1.0, 2.0]` builds one and three numbers are refused. `std/graphics/vector` implements it for `Vec`. |
| `FromNat` | `fn fromNat(n: Nat) -> Self` | An integer literal where a type that implements it is expected, and an operand of an operator whose other operand has that type: `oddSum(k) + 1`. `Nat` is std/logic's. `std/types/builtins` implements it for the numbers, whose literals are typed as before; a program implements it only for a type that itself exists only in proofs, because a run-time natural number does not exist. |
| `Bytes` | `fn bytes(self) -> Array<UInt8> where value.length == self.byteLength`, `fn byteLength(self) -> Int64` | The byte view of a `String`: `bytes(s)` and `s.byteLength`, and a clause's `byteLength` is a length as `length` is. `std/types/builtins` implements it for `String`; on a user type `s.bytes()` calls its member, and `x.byteLength` is not read through it. |
| `Length` | `fn length(self) -> Int64` | `x.length` on a user type, which then has no field `length`. A member's result clause states what callers know, `where value == self.data.length`, and is what a clause's `x.length` reads. |
| `Hashable` | `fn hash(self) -> UInt64` | Admits a type as a `Map` key, with `Eq` where it owns heap or a payload. |
| `Contains` | `fn has(self, k: Key) -> Bool` | `x.has(k)` on a user type, and the call a key type's rule makes. `std/types/builtins` implements it for `Map`. |
| `Fallible` | `type Output`, `type Failure`, `isSuccess`, `success`, `failure`, `fn fail(f: consume Failure) -> Self` | `?` on a value of the type, and its failure returned in a function result of the type. `std/option` and `std/result` implement it. |
| `Num` | none; it requires `Ord`, `Add`, `Sub`, `Mul`, `Div` and `Neg` | The operators every number has, on a parameter bounded by it. `%` is not one of them, since `Float64` has none: bound the parameter by `Rem`. `std/types/builtins` implements it for the numbers, and `impl Num for Ratio {}` makes a type with those operators one (`examples/numbertypes.vyrn`). |

### Implied impls

A type has `Eq`, `Show` and `Hashable` with no `impl` line where every field has them:

```vyrn
import { print } from "std/io"

type Point = { x: Int64, name: String }

fn main() -> Int64 {
    let p = Point { x: 1, name: "a" }
    print(p)
    print(p == Point { x: 1, name: "a" })
    return 0
}
```

This prints `Point { x: 1, name: a }` and `true`. `examples/implied.vyrn` shows each form.

- The rule is the protocol's, not the type's: a protocol that states a `derive` for each of its members is implied for every type whose fields have what the `derive` asks of them, and a program's own protocol may be one (`examples/derived.vyrn`). `impl Eq for Point {}` writes the same impl by hand.
- A union compares and prints the case it is. A tuple, an array, a map, an `Option` and a `Result` compare and print when their elements do; a map is equal to one with the same entries in any order. An array and a map have no `Hashable`, so neither is part of a `Map` key.
- An impl the program writes wins. A union with a case that writes its own impl has none implied, because the derived members would pass the case's own over: write the union's.
- `Hashable` requires `Eq`, because equal values hash alike. A type that writes its own `Eq` has no implied `Hashable`: it writes the `hash` that agrees with it.
- An implied impl reads every field, so a module asks for one only where it may read each, down through the fields of its fields: a record with a private field is compared and printed by its own module, and by others once that module writes the impl.
- A protocol that states theorems is never implied: `impl LawfulEq for Point {}` asks for its proof.
- `==` takes two values of one type. A `Circle` and a `Shape` are two: write the `let` with the union's type.
- A field that is a function has no `Eq` and no `Show`, so a record that holds one is refused, and the message names the part. So is one that holds an `any P` with no `impl Eq for any P`. A C library's type (`extern "z" type z_stream`) has none of the three: what its pointer means is for the library.

## Projections

A member whose result carries a capability, `-> read T` or `-> modify T`, is a projection. It returns a place inside its receiver, not a copy. It is never called: every access site inlines its body, so the borrow cannot outlive the access.

```vyrn
type Window = { data: Array<Int64>, start: Int64 }

impl Index for Window {
    fn at(read self, i: Int64) -> read Int64 {
        return self.data[self.start + i]
    }
}
// w[2] reads self.data[self.start + 2] in place
```

- A type's own `impl` may have projections too, without a protocol. `fn parts(self) -> read Parts { return self.inner }` in `impl Model` lends the parts to read, so `m.parts().names[0]` and `for n in m.parts().names` copy nothing, and `inner` stays private. A name that a prelude protocol projects, such as `at`, belongs in an `impl` of that protocol. One that may be changed too is a named part, below.
- The body of a projection may read the type parameters of its impl, as `N` in `impl<T, N: UInt32> Index for Ring<T, N>` (`examples/sizedplaces.vyrn`).
- A projection may return `x.nth(i)`, the element of an array or the key of a `Map` in place, so a container that holds one is walked by `for` without a copy: `fn nth(self, i: Int64) -> read K { return self.items.nth(i) }`. An `nth` that computes its value is no place, and is refused there.
- The inlined body reads as the module that wrote it: a projection may use private fields and functions of its module, and every module indexes and walks the container.
- A projection may compute before its `return`; those statements run in the caller's frame, and the index expression runs once.
- A projection may pick its place by an `if`: `return if i < self.near.length { self.near[i] } else { self.far[i - self.near.length] }`. A read borrows the place of the arm taken, and a store or a call that changes the element runs in that arm ([pickedplaces.vyrn](../examples/pickedplaces.vyrn)). Such a call takes no argument before the element that itself makes a call: bind that argument to a name first.
- `at` answers `x[i]` for `Index`, `atSet` (`modify self` to `-> modify T`) answers `x[i] = v` for `IndexStore`, and `nth` serves `Iterate`. Any other name dispatches at a method call: `ledger.tag(i)`.
- An index that may miss returns the entry of a map its type holds: with `at` as `-> read Option<V> { return self.m[k] }` and `atSet` as `-> modify V { return self.m[k] }`, `c[k] ?? d` and `c[k] = v` work on the container as on the map.
- What a member with `-> modify T` gives is a place wherever a place is changed: `c.entry(k) = v`, `c.entry(k) += v`, `c.entry(k).field = v`, `c.entry(k).push(v)`, and as the argument of a `modify` parameter. The member runs once. A change of what a `-> read T` member or a function gives is refused, because it would be lost. So is a second such member in one place, `c.entry(a).entry(b) = v`: pass `c.entry(a)` to a function, and call the second there.
- A projection may return what another member gives of a place in `self`. A container that holds a map gives its entries by `impl GetOrInsert`, whose body is `return self.m.getOrInsert(k, missing)` ([entry_or_default.vyrn](../examples/entry_or_default.vyrn)).
- `atSet` may change `self` before its `return`, so a container may add a missing key when it is written, and `c[k].push(v)` works on it.
- A result `-> read Option<T>` whose body tests for a miss is optional, and needs a name of its own. It is consumed only by `if let Some(v) = x.tryAt(h) { .. } else { .. }`, which reads the element in place on a hit and builds no `Option`.
- A protocol may declare a projection requirement; the impl satisfies it with a projection of the same name, receiver and signature.

### Named parts

A function of an `impl` of a type, with no protocol, may give a place inside `self`. It is a named part of the type, read and changed as a field is:

```vyrn
type Point<T, N: UInt32> = { parts: Array<T, N> }

impl<T, N: UInt32> Point<T, N> {
    fn x(modify self) -> modify T {
        return self.parts[0]
    }
}
// p.x reads self.parts[0] in place, and p.x = 4.0 writes it.
```

- It takes `modify self` alone, gives `-> modify T`, and its body is one `return` of a field or an element of `self`. It may go through another named part.
- It is written without parentheses, and a value held without `mut` is read only.
- Its name is that of no field. Another `impl` of the type may add parts with other names.
- It reads as the module that wrote it, so its place may be a private field.
- A part of an array with a size exists if the array is long enough: `p.z` of a `Point<Float32, 2>` is refused when the program is checked (`examples/namedparts.vyrn`).

## Modules and imports

A file is a module. `export` decides what leaves it.

```vyrn
import { hexEncode, urlEncode } from "std/encoding"
import { scale as scaled } from "./lib/mathutil"
import * as math from "std/math"
import type { User, Port } from "./user.schema.json"
```

- A relative specifier resolves beside the importing file, with `.vyrn` appended. `std/name` is the standard library. A bare name resolves through the manifest's `dependencies`.
- `import { a as b }` binds `a` under the local name `b`. `import * as ns` reaches the exports as `ns.name`.
- Importing a name the module does not export is refused. An import cycle is refused.
- `export to "./editor", "std/web/pages" fn f()` names the only modules that may import `f`. Each path resolves as an import written in the exporting module would; one that does not resolve is refused. Any other import of `f`, a namespace use of it, or a generator call of it is refused with a sentence naming the permitted importers. An import a generator writes is judged as whoever wrote its `import` keyword: the module that holds the quote for quote text, and the input file for text `codeAt` copied. The declaration is still an export everywhere else: in `moduleInterface`, a contract and the module's own uses. `vyrn doc` leaves it off the module's page, and editor completion offers it only where it may be imported. `to` is a word only after `export`, before a path; an `extern fn` takes none.
- `export module to "./editor", "std/web/pages"` before the first declaration of a file names the only modules that may import the file at all, a namespace import included. Paths resolve as in `export to`, and an export with its own `export to` keeps that list. `module` is a name everywhere else.
- Every module links into one program. Two modules may export one name; a module that imports both under the same name is refused. Rename one with `as`, or import it as a namespace. A private name stays private to its module.
- An `impl` applies program-wide, wherever it is written.
- `print` comes from `std/io`, and `panic`, `assert` and `assertEq` from `std/assert`. A module that calls one without the import is refused with the import line to add.
- `main` is root-module only. Module state exists in every module and is private to it; `export let` is refused, so export accessor functions.

`import type { .. } from "x.schema.json"` synthesizes refinement types from a JSON Schema document. Bounds, lengths and patterns become `where` clauses, `minItems` equal to `maxItems` is the length of an `Array<T, N>`, `required` decides `Option`, `$defs` entries are importable, a `const` becomes a literal type, and an `enum` of strings, integers or booleans a union of literal types. A `oneOf` of `$ref`s is the union of the records they name, and one of tagged members, as `jsonSchema` writes a union, is the union of a record per tag, which the import may name. `Ok` and `Err` together are a `Result`. A case that holds no object is refused, because a case is a record. A root `title` that is also a `$defs` key is refused. A schema keyword Vyrn cannot express is refused, never weakened.

A remote specifier is `github:owner/repo@ref/path`, `gist:user/id[@rev]/file` or an `https://` URL. The first resolve pins it in `vyrn.lock` as specifier, immutable URL and SHA-256; every later load verifies the hash against the cache under `~/.vyrn/cache`. `--offline` never fetches. A remote module's relative imports stay inside its pinned base.

`vyrn.von` names the project: `main` (the entry file), `dependencies` (alias to specifier), `toolchain` (tool to version, pinned in the lock like any dependency), and the artifact and audience keys [tooling.md](tooling.md) describes. A single file needs none of it.

### Module state

A top-level `let` or `let mut` lives for the whole program and is shared by every function in its module. State initializes once, before `main`, in link order: a module's dependencies first, then its own bindings in declaration order.

- An initializer may use literals, operators, builtins and functions imported from another module. Calling a function of the same module is refused, because its state may not exist yet.
- An initializer that reads a later binding is refused.

An exported handler reads and writes module state across calls from a host, so a host can drive an event loop: see `export extern fn` below.

## Generators

A `gen fn` is ordinary Vyrn that runs while the program compiles and returns Vyrn code. An import target can be a call to one.

```vyrn
// gentable.vyrn
import { join } from "std/generator/code"

export gen fn squares() -> Code {
    let mut arms: Array<Code> = []
    let mut i = 1
    while i <= 9 {
        arms.push(vyrn"if n == \{i} { return \{i * i} }")
        i = i + 1
    }
    return vyrn"""
        export fn squareOf(n: Int64) -> Int64 {
            \{join(arms, vyrn"\n")}
            return 0
        }
        """
}

// main.vyrn
import { squares } from "./gentable"
import { squareOf } from squares()
```

- The loader runs the call with constant arguments, caches the result by content, and links the returned code as an ordinary module. An imported generator that does not return `Code` is refused. A call may leave out its last arguments where the generator has defaults for them: `pages("./pages")` calls `gen fn pages(dir: String, own: String = "", kit: String = "")`. The default runs in the generator and is no input path: a generator reads only what its caller writes. `vyrn emit-gen file.vyrn` prints what each generator wrote.
- Only a `gen fn`, a test, a bench or the `from` of an import calls a `gen fn`, because no run reaches one. A lambda inside one of them counts as inside it.
- A generator is comptime-pure, and so is everything it calls: no `extern`, module state, `print`, `writeFile`, `readLine`, `args`, clock, entropy or wait. A call to one is refused, naming it. So a generator gives the same answer on every machine.
- A generator may read with `std/files`'s `readFile`, `readFileBytes` and `listDir`, limited to the paths its caller passed. `fileInfo` and `exists` are refused: a modification time changes where the bytes a cached result depends on do not.
- `appPath(p)` answers an input path, limited like a read, as the project root spells it: the directory of `vyrn.von`, or without one the entry file's directory. Two importers that spell one input differently get one answer. A path outside the project answers as spelled under `std/` or a dependency's name, and any other stops the generation.
- `moduleInterface(path)` reflects a module's exported functions and types as a `ModuleInterface` record. `moduleCode(path)` answers the same record inside a `ModuleCode`, with each type a generator writes paired with itself as `Code`. `contractOf(Name)` reflects a contract. All three work only during generation.
- A `TypeInfo`'s `shape` is its declaration as an array of `TypeNode`s, node 0 the root: record fields, a union's records, arrays, `Option`, `Result`, `Map`, and each `where` as source. A declared name is a `named` leaf, found in `ModuleInterface.types`.
- `lex(src)` runs the compiler's lexer over text. Text that does not lex is one token of kind `error`, whose text is the refusal at its line and column. `std/generator/text-scanner` is a comment- and string-aware cursor for other languages.
- `vyrnModule(src)` and `vyrnType(src)` read text as a module or a type with the compiler's recognizer and answer its nodes as `Array<VyrnNode>`: a rule of `vyrn.syntax`, a byte range of `src` and the kids, as indices. A rule's node follows its kids, so the last node is the root. A declaration that does not parse has no node, a token no declaration starts with is an `Item` with no kids, a function's or an impl member's body is one unread `SkimBody` (a projection's is read, and so is each member of an impl of a protocol the language calls unspelled, such as `Eq` or `Show`, or of one that binds an associated type), and text that does not lex has no nodes. A generator copies text it cannot read, and the compile of what it wrote refuses it where the author wrote it. For an island, pass the slice and add its offset.
- `codeRuns(src)` runs the compiler's classifier over text and answers its coloured runs as `CodeRun { start, stop, class }`: a byte range and a stylesheet class, in source order. Text in no run has no colour, and text that does not lex has no runs.
- `valueChains(src)` answers the `if` chains of `src` that compare one value with constants in three or more branches, as `ValueChain { line, col, branches, subject }`, in source order: what the editor offers to turn into a `match`. It reads text and knows no type. Text that does not parse has none.
- `testImports(src)` answers the lines of the braced imports of `src` that only its `test` and `bench` blocks spell, in source order. An imported module skips these imports, because it skips those blocks; text that does not lex has none.
- `syntaxParser(path)` reads a `.syntax` grammar, limited to the paths the generator's caller passed, and answers the parser it writes as `Code`. A grammar that does not load is a report at its line and column. `std/generator/syntax`'s `syntax` is the generator import that calls it.
- A generator reports a diagnostic with `std/generator/diagnostics`'s `report`, which returns `Code`; every tool shows it at the file and line the generator read.

### Code quotes

A generator returns `Code`, a value only generation has. `vyrn"..."` and `vyrn"""..."""` are code quotes, legal only in generation. The quote's text is parsed when the generator itself is checked, so a typo in it is a diagnostic in the generator's file. It parses as declarations, statements, an expression, a type, or one item of a record literal, a `match` or a parameter list, where a parameter may have a default. A quote holds holes only; logic lives in ordinary functions that return `Code`.

```vyrn
import { join } from "std/generator/code"

export gen fn getters(fields: Array<String>) -> Code {
    let mut fns: Array<Code> = []
    for f in fields {
        fns.push(vyrn"""
            export fn get\{name(f)}(r: Row) -> String {
                return r.\{name(f)}
            }
            """)
    }
    return join(fns, vyrn"\n")
}
```

A hole means what its type says:

| Hole holds | Becomes |
|---|---|
| `Code` | its text, verbatim |
| `Name` | an identifier |
| `String` | a string literal, always |
| number or `Bool` | a literal |
| `Array<Code>` | refused: write `join(xs, sep)` |
| `Option<Code>` | refused: write `x ?? vyrn""` |

A hole inside a `//`, `///` or `//!` comment writes plain text: a `String` as written, a `Code` as its text, a number or `Bool` as it prints. Each newline in that text continues the comment on a new line with the same prefix, so the text never leaves the comment.

A hole glued to a word (`get\{n}`) writes part of a name, so it takes a `Name`. A hole stands for any number of declarations or statements where one of them may stand, and for a whole list where it is alone in that list's brackets. A hole cannot stand in a string literal of the quote's text. A quote that opens with a newline after `"""` drops that newline, its closing line, and the closing line's indentation from each of its lines. A multi-line `Code` spliced into a hole is re-indented to the hole's line; text `codeAt` copied never is.

The whole `Code` API:

| Piece | Import | What it does |
|---|---|---|
| `vyrn"..."`, `Code + Code` | none | a quote, and concatenation |
| `name(s) -> Name` | none | checks that `s` is one identifier; a generator cannot build a `Name` any other way |
| `join(xs, sep) -> Code` | `std/generator/code` | `xs` with `sep` between each pair |
| `codeAt(path, line, col, text) -> Code` | none | copies `text` from an input the generator read, checked against the bytes the host read there |
| `at(c, path, line, col) -> Code` | none | shows an error in `c` at `path:line:col` |
| `report(..)`, `reportHere(..) -> Code` | `std/generator/diagnostics` | a diagnostic the loader shows |
| `render(c) -> String` | none | the text, for a test; a report writes none |

Each span of a `Code` value has an author: a quote's text is written by the module that holds the quote, text `codeAt` copied by its input file, and a `String`, number, `Bool` or `Name` in a hole by the call site. `at` moves where an error shows, never the author. An import a generator writes is judged as its author (see `export to`), so `export to` a generator's module admits the imports its quotes write, and a generator cannot copy past it an import its caller may not write. A relative specifier resolves beside its author: text `codeAt` copied beside its input file, quote text beside the module that holds the quote, and a `String` in a hole beside the file that wrote the generator call. A name the call site wrote, such as a handler's `Name`, resolves in the file that wrote the generator call without an import; a name a quote spells resolves in the quote's module. `name`, `codeAt`, `at` and `diag` mean the builtin only in a call that is no method call and passes their argument count, so `w.at(1)` and `at(w, 1)` stay `Index`'s.

### A grammar writes a parser

`import { parseFile, File, Row } from syntax("./x.syntax")` writes a parser as ordinary Vyrn code, which runs at generation and at run time alike. `std/generator/syntax` exports `syntax` and `SyntaxError<R>`, and `std/generator/syntax.syntax` is the file format. A `.syntax` file is an input like any other, named through the `inputs` globs.

- Each rule no other rule reads is a start rule, apart from `trivia`, `token` and `scan`. It writes `parse<Start>(text: String) -> Result<Start, Array<SyntaxError<Row>>>`, which refuses text the rule leaves unread.
- Each start rule also writes `is<Start>(text: String) -> Bool`, the refinement type `<Start>Text = String where is<Start>(value)`, and `parsed<Start>(text: <Start>Text) -> Start`. A string literal where a `<Start>Text` is wanted is read with the grammar when the program is checked, and a refusal stands at its line and column inside the literal, in its catalogue's sentence. A function that takes a `<Start>Text` passes the check on to its callers' literals. Any other value is checked where it crosses, as for any refinement type, and an interpolation is never read at compile time. The rows a reader raises are not part of the check. The editor colours such a literal with the grammar.
- `Row` is a union with one record per `^Row` and per `row` line, with one `String` field per hole in the order the file first names them. `row Mismatch(open, close)` states a row a reader raises and its holes, because a grammar compares no names. A grammar holds no sentence, so a reader states each row's in one `match`.
- `SyntaxError<Row>` holds the row, a 1-based `line` and `col` in bytes, and `end`, the byte offset past the refused token. A parser answers with its own `Row`, so one grammar's refusal has no type in another.
- A syntactic rule commits and reads tokens, with `trivia` between them. A lexical rule backtracks and reads bytes. A character outside ASCII counts as a letter.
- `group NAME = Rule Rule` names the lists that some rules hold, for a reader that lays text out. The parser it writes ignores the line.
- `embed(extent, Rule)` matches the lexical `extent`, then parses exactly that text with `Rule`. A label on it in a syntactic rule holds `Rule`'s tree, whose spans are offsets of the whole text, so a refusal in an island names its true line.

A label is a field, and every record holds its `start` and `end` byte offsets:

| The rule or label | Its type |
|---|---|
| `name:X` | a field of `X`'s type |
| a label on `*`, `+`, `many` or `list`, or twice in a sequence | an `Array` of it |
| a label on `?`, or in only some alternatives | an `Option` of it |
| a label on a lexical rule, a literal or a group | `Lexeme { text, start, end }` |
| no label, a choice of rule references | a union with a record `<Rule><Reference>` per alternative, whose `value` is the alternative's tree |
| no label, one required reference | that reference |
| any other rule | a record of its span alone |
| `climb` | a union of `<Rule><Operand>` and `<Rule>Op`, whose `value` is a `<Rule>Binary`, where `<Rule>Binary` is `{ left, op, right, start, end }` |
| a lexical start rule | `Lexeme` |

The writer refuses a grammar at its line, with a report, when a rule reads a flag no rule sets, when a label holds two types or no field can spell it, when an alternative that keeps nothing stands beside one that keeps a rule, when rules reach each other through references alone, or when two written names clash. A rule reached through such a cycle has a label in its place: `Paren = '(' inner:Expr ')'`.

### Contracts

A `contract` declares the exports a module may have. A generator compares a module with it; the compiler checks nothing else about it.

```vyrn
export contract Page {
    fn head() -> Head = noHead()
    fn data() -> Query<T> = noQuery()
    let title: String = ""
}
```

- A member is `fn name(types) -> R` or `let name: T`. A `= default` makes it optional and gives the value a generator substitutes.
- A name may appear several times with different signatures; the module supplies one of them.
- `fn *(..) -> R` is the open rule: it admits any other export whose result is `R`. A contract without one is closed.
- Type parameters are open per member: `Query<T>` admits any `T`.
- `contractOf(Page)` in a generator yields a `ContractInfo`, and `std/generator/contract`'s `checkContract` compares it with a `moduleInterface`.

## Host interop

`extern fn name(..) -> R` declares a function the WebAssembly host supplies from the `vyrn` import namespace. Only a call crosses the boundary; on a target with no such host, the call traps with ``extern `name` is not available on this target``. Such a function has no `effects` clause: its effect is `extern`. The clock and entropy are `intrinsic fn` declarations in `std/time` and `std/random`, so only std reads them.

`export extern fn name(..) { .. }` is an ordinary function that is also exported to the host, so a browser timer or button can call it. The host may call it while it answers a call of an `extern fn`. So a call of an `extern fn` counts as a write of every module state that an export of the program writes before it first waits: what the caller still reads there needs a `.copy()`.

An extern signature may use `Int64`, the sized integers, `Float64`, `Float32`, `Bool`, `String` and `Array<UInt8>`, which is a `Uint8Array` in JavaScript. Any other type is refused at the declaration.

`intrinsic fn name<T>(..) -> R effects a + b` declares a function the machine supplies: a signature, a doc and the effects of a call, and no body. Only a std module may declare one; any other is refused at the declaration. A module calls it after it imports it, as any std function: `print` is `std/io`'s and `panic` is `std/assert`'s. Each word after `effects` names an effect in camel case (`writeOutput`, `trap`), and a word that names none is refused. A result spelled `Never` is a call that does not return. A result clause after the result type, in the grammar of a function's, is a postulate: no body proves it, and every call assumes it. An `intrinsic fn` member of an `impl T { .. }` in the home of `T`, named by a builtin's method (`Array.push`, `Array.pop`, `Array.swapRemove`) or by a builtin with no method spelling (`String.bytes`), states what each call of that builtin assumes, over the call as the compiler writes it (`xs.push(v)` is `xs = push(xs, v)`); the compiler reads it, and no program calls it by name.

`intrinsic type Name<T>` declares a type the compiler supplies: its spelling, layout and operations are the compiler's, and the declaring module is its home. Only a std module may declare one; any other is refused at the declaration. `std/types/int64`, `std/strings` and `std/arrays` declare `Int64`, `String` and `Array<T>`.

### C libraries

`extern "name" fn f(..) -> R` declares the C function `f` of the library `name`, and `extern "name" type T` a C type the program holds by pointer. `vyrn.von` says what `name` is under its `libraries` key ([tooling.md](tooling.md), Libraries of other languages): a record whose type says who builds it, `CLibrary` for C, and holds what that needs, such as the headers, the project's own C files and what to link. Only the root project's manifest counts, so a dependency calls no library the project does not name. The project's entry may take its description `from` the directory of a dependency that has its own C.

```vyrn
extern "sqlite3" type sqlite3
extern "sqlite3" fn sqlite3_open(path: String, db: modify Option<sqlite3>) -> Int32
extern "sqlite3" fn sqlite3_errmsg(db: sqlite3) -> String
extern "sqlite3" fn sqlite3_close(db: sqlite3) -> Int32

export type Database = { at: sqlite3 }

impl Owned for Database {
    fn release(consume self) {
        sqlite3_close(self.at)
    }
}
```

The declaration is what the program trusts, so a function or a C type is never exported: one module holds it and exports functions that call it. `Database` above is such a surface, whose field no other module reads and whose `release` closes it once. A type whose library ends its values, as Rust does, is different (Rust crates, below).

| In the declaration | In C |
|---|---|
| `Int8` to `UInt64`, `Int64`, `Bool`, `Float32`, `Float64` | the type of that size |
| `String` | `const char*`, a copy that ends in a NUL. A text that holds a NUL ends the program |
| `Option<String>` | the same, and `None` is `NULL` |
| `Array<T>` of a number | two arguments, `const T*` and the number of elements |
| `modify Array<T>` | two arguments, `T*` and the number of elements. C writes in place and cannot change the length |
| `modify` of a scalar | `T*`, read and written: one value in a place of its own, also for `xs[0]`. C that writes more writes over other memory, so lend it the array |
| `T`, a C type | `T*`, never `NULL` |
| `Option<T>` | `T*`, and `None` is `NULL` |
| `modify T`, `modify Option<T>` | `T**` |
| `R`, a C record (below) | the struct `R`, by value, also as a result |
| `modify R` | `R*`, read and written |
| `Array<R>`, `modify Array<R>` | as an array of a number: `const R*` or `R*`, and the number of elements |
| `fn(A) -> R` (below) | a function pointer `R (*)(A)` |
| a result `String`, `Array<UInt8>` or an `Option` of one | `const char*`, copied up to its NUL. A `String` must be UTF-8, and `NULL` needs the `Option` |

C has no form for an `Option` of a number, a `Result`, another array as a result or an `extern impl`, and `std/foreign/c` refuses each at its line.

- clang compiles each call against the library's own header and refuses, at the declaration's line, a wrong number of arguments, another pointer type, an integer the parameter or the result cannot hold, and a missing or invented result. It does not tell the elements of an `Array<Int64>` or an `Array<UInt64>`, or what a `modify Int64` points at, from another pointer: C has two 64-bit integers and the declaration does not say which.
- A program cannot read through a C type, make one, compare two or write one as text or JSON.
- What stays trusted: C keeps inside the memory it is lent, does not keep it after the call, and a pointer is still open when it is passed.
- A parameter may be a function: `extern "work" fn fold(n: Int64, by: fn(Int64, Int64) -> Int64) -> Int64`. The library calls it while its own call runs. The function takes numbers, texts, arrays, records and types of the library, and an `Option` only of such a type. It returns a number, a `Bool`, a `String` or nothing. In C it takes no array and returns no `String`, because C does not say how long the one is and who frees the other.
- What the library lends to such a function is copied into the program's memory first. Numbers and pointers are not. A function the library calls may use the library again, may change module state that the call is not lent, and may not wait: a call that gives one that waits is refused.
- A function that stops the program (an index out of bounds, `panic`) ends all of it, also in a program that listens, because the library's own functions cannot go on.
- C may keep a function pointer or call it from another thread, and no declaration shows it. Such a call ends the program with a message. So does a `NULL` for a parameter that is no `Option`.
- `extern "shapes" type color = { r: UInt8, g: UInt8, b: UInt8, a: UInt8 }` declares a record that C has too, the struct `color`. Its fields are integers, `Float32`, `Float64`, `Bool`, a fixed array of these, and a C record declared above it. They keep the order they are written in, as in C, so an array of them is C's array and crosses without a copy. clang refuses, at the record's line, a field of another name, type or place and a struct with more fields. In Vyrn it is a record as any other: a literal builds it, its fields are read and written, and `==`, `print`, `toJson` and a map's key take it. Only a module that says `export extern "shapes" type` gives it to others.
- A C record fits no other record, and no other record fits it, even one with the same fields: a record of Vyrn has its fields in the order that takes the least memory (`compiler/vyrn-cli/tests/check/a_record_of_c_fits_no_other_record.vyrn`). Build the one from the fields of the other.
- A call holds its thread, so other tasks wait. Its effect is `foreign`: a job of `std/parallel` and a generator refuse it, and a thread of `beside` may make it. One thread at a time is in a C library, so a long call holds up other calls of the same library alone.
- `extern "work" fn compress(data: Array<UInt8>) -> Int64 effects waits` makes each call on another thread. The call waits, so it is written `await compress(data)`, other tasks run meanwhile, and `both` runs two such calls at once. It costs about 25 microseconds more than a direct call, so it is for a function that takes longer than that. `errno` crosses with the call, there and back. What else C keeps for a thread, such as the text of `dlerror`, does not: read it in a C function of the project that makes both calls.
- The function that waits keeps what it lends until the call ends: a `modify` argument is written nowhere else, and module state is passed as a `.copy()`. Nothing can stop a library, so a task cancelled during the call ends when the call does, and a program that ends waits for it in `vyrn run`.
- Such a function takes no function parameter. Calls of one library may then run at the same time, and from different threads. C cannot say whether it allows that, so read its documentation before you write the clause.
- `vyrn build` links the library, and `vyrn run`, `test`, `bench` and `serve` load it. Both need clang for C. The library of `std/gpu` needs nothing, because `vyrn` holds it. A `browser` artifact and `vyrn build --target wasm` have a library with `page: true` in `vyrn.von`, and refuse any other: the module holds a Rust crate, and the page gives the functions of a C library. A `wasi` artifact refuses a program that calls a library.

### Rust crates

A `RustLibrary` of `std/foreign/rust` builds a library from Rust crates with Cargo ([tooling.md](tooling.md), Packages). The declarations are those of C, and more has a form:

```vyrn
export extern "regex" type Regex

extern "regex" impl Regex {
    fn new(pattern: String) -> Result<Regex, String>
    fn isMatch(self, text: String) -> Bool
    fn replaceAll(self, text: String, with: String) -> String
}
```

`extern "name" impl T { .. }` declares functions of the type `T` of a library, each without a body: `Regex.new(p)` and `r.isMatch(t)` call Rust's `Regex::new` and `is_match`. It also says that the library ends the values of `T`. So a `Regex` is released as any value that owns memory, Rust's `Drop` runs then, and the module may export the type. `extern "name" impl T {}` says only that.

| In the declaration | In Rust |
|---|---|
| a number, `Bool` | the type of that size. `usize` and `isize` are `Int64` or `UInt64`, `char` is `UInt32`, and a value that does not fit ends the program |
| `String` | `&str` |
| `Array<T>`, `modify Array<T>` of a number or a record | `&[T]`, `&mut [T]`, read and written in place |
| `modify` of a number or a record | `&mut T` |
| `T`, `modify T`, `consume T`, a type of the crate | `&T`, `&mut T`, `T` |
| a record | the struct, by value |
| `Option<X>` of a number, a `String` or a type of the crate | `Option` of the same |
| a result `String` | anything that converts into a `String` |
| a result `Array<T>` | a `Vec<T>`, a slice, or anything else that gives one `T` after another |
| a result `Option<X>`, `Result<X, Y>` | the same. `Result<Bool, Y>` is also Rust's `Result<(), Y>`, and a `String` as `Y` is the text of any error |

- A name follows the style of each language: `isMatch` calls `is_match`, and the field `maxSpeed` is `max_speed`. A type keeps its name.
- rustc compiles each call and refuses, at the declaration's line, a function that is not there, another number of arguments, another type, and a function that wants to keep what it is lent.
- A result `String` or `Array<T>` of 4 KB or more stays where Rust put it, in a program that `vyrn build` makes. It is an array as any other, and Rust frees it after the program has released it, at the latest before the next call that returns one. A smaller one is copied, and so is every one in `vyrn run` and with `--clang`. `vyrn.von` can leave the allocator to a crate ([tooling.md](tooling.md), Packages), and then each is copied too.
- A record is the crate's struct if one has its name, and otherwise a struct that `std/foreign/rust` writes, which the project's own Rust files call `crate::Name`. Where Rust orders the fields in another way, the record is refused and the message says what to change: `#[repr(C)]`, or the fields in Rust's order.
- A function parameter is a closure, which fits `impl Fn`, `impl FnMut` and `impl FnOnce`. It may return a `String`. rustc refuses a crate that keeps it or gives it to another thread. A `&dyn Fn` or a `Box<dyn Fn>` needs a line of the project's own Rust, under `sources`.
- With `effects waits`, rustc refuses, at the declaration's line, a type of the crate that may not cross to another thread, such as one that holds an `Rc`.
- A panic ends the program with `the Rust function f panicked at`, the place in the crate, its message and the place of the declaration.
- A crate needs Cargo and a linker: clang, or on Linux and macOS the `cc` that Rust itself needs.
- What stays trusted is what the crate's own `unsafe` code does.

### A module as a library

An artifact can be a package of another language, which the module that declares its record writes: a `RustCrate` of `std/foreign/rust` is a Rust crate ([tooling.md](tooling.md), Packages). The package has each function that the entry marks `export`.

- A parameter is a number, a `Bool`, a `String`, an `Option` of one of these, a record whose fields are exported and hold numbers, `Bool`s, fixed arrays of these or such records, or an `Array` of numbers or of such a record. A result is also an `Option` or a `Result` of all these, or nothing. Anything else is refused at the function, as are type parameters, `modify` and a function that waits.
- Each rule of a parameter, of its fields and of its elements is checked at the call.
- A trap or a failed check ends the call, and the caller gets its message. If the function had begun and the program has module state that may change, that state is lost: each later call on the value fails and says so, and the caller makes a new one. Otherwise the value is as before the call.
- The caller makes values of the package. Each has its own memory and module state, and its initializers run when it is made.
- The entry may not reach a capability such as `fs` or `net`. It can print, read the clock and take random numbers.

## Input and output

`print(x)`, imported from `std/io`, writes `x` and a newline to standard output. A module imports each call below; the file calls are `std/files`'s. Paths are relative to the working directory.

| Call | Result |
|---|---|
| `writeStdout(bytes)`, from `std/io` | Writes raw bytes. |
| `args()`, from `std/env` | `Array<String>`: the arguments after the program name. |
| `env(name)`, from `std/env` | `Option<String>`: an environment variable, `None` where it is not set. An artifact for a page may not read one. |
| `exit(code)`, from `std/process` | `Never`: ends the program with `code` modulo 256. No later code runs, and what was printed is written first. |
| `readLine()`, from `std/io` | `Option<String>`: the next line of standard input, `None` at the end. |
| `readFile(p)`, `readFileBytes(p)` | `Result<String, FileError>`, `Result<Array<UInt8>, FileError>`. |
| `writeFile(p, b)` | `Result<Bool, FileError>`. `b` is text or bytes. A file that is there is truncated first. |
| `appendFile(p, b)` | `Result<Bool, FileError>`. `b` is text or bytes. Writes at the end; a missing file is created. |
| `copyFile(a, b)`, `renameFile(a, b)`, `fsyncFile(p)` | `Result<Bool, FileError>`. |
| `removeFile(p)`, `removeDir(p)` | `Result<Bool, FileError>`; `Ok(false)` where nothing was there. `removeDir` removes only an empty directory. |
| `createDir(p)` | `Result<Bool, FileError>`; creates the missing directories above `p` too, and answers `Ok(false)` where `p` was there. |
| `fileInfo(p)`, `exists(p)` | `Result<FileInfo, FileError>`, a record of `isDir`, `size` and `modifiedMs`; and `Bool`. |
| `listDir(p)` | `Result<Array<DirEntry>, FileError>`: each entry's `name` and whether it is a directory, by name. |
| `toJson(x)` | The canonical JSON `String`: fields in declaration order, no whitespace, a `None` field omitted. A union of records writes `{"Circle":{..}}`, and `"Nil"` for a member with no field; where one field holds a literal of its own in each member, as `kind` does, a value is that record alone. |
| `validate<T>(v)` | `Validation<T>`: `v` as a `T`, or every rule that failed. `v` has the fields of `T`, each of its type without the rule. |
| `checkRules<T>(v)` | `Array<RuleCheck>`: every rule of `T` for `v`, where `holds` is `Some(true)`, `Some(false)`, or `None` for a rule that an earlier failure leaves unchecked because it could trap. |
| `rulesOf<T>()` | The same list with no value: every `holds` is `None`. |
| `fromJson<T>(s)` | `Validation<T>`. Runs every `where` clause, ignores unknown fields, and reports every problem with its path. An `Array<T, N>` takes exactly `N` elements. A union decodes its base and holds where one member's rule does; its issue names the union. |

`std/files/safe-writes` persists a typed value: `writeAtomic(path, toJson(value))` replaces the file whole, and `loadFile<T>(path, s -> fromJson<T>(s))` answers `Missing`, `Unreadable(why)`, `Corrupt(issues)` or `Loaded(value)`.

`vyrn serve` runs a program that declares `fn handle(req: Request) -> Response`, and `vyrn build` makes a native server of one that declares no `main`. A `main` starts a server itself with `await serve(handle, at)` from `std/web/server`. `Request` and `Response` are records of `std/http`; a body is an `Array<UInt8>`, request header names are lowercase, and a response's headers are a list, so a name may repeat.

### Logging

`logger(name)` of `std/log` returns a logger, and `log.trace`, `log.debug`, `log.info`, `log.warn` and `log.error` write `[LEVEL] name: message` to standard error. `setLogging(level, sink)` chooses the lowest level that is written and the sink the lines go to:

```vyrn
import { setLogging, Debug, Stdout } from "std/log"

fn main() -> Int64 {
    setLogging(Debug, Stdout)
    return 0
}
```

The setting is one for the program and starts as `Info` and `Stderr`. The last call wins, so the program makes it and a library does not. A server without a `main` makes it in a top-level `let`: `let logging = setLogging(Info, Stdout)`. A call below the lowest level writes nothing, but its text is built.

A sink is `Stderr`, `Stdout`, `LogFile { path: "app.log" }`, or a value of any type with `impl LogSink`, whose `write` gets each line as a `LogLine`: its level, logger, message and fields.

`log.with("user", 42)` is a logger that has a field on each line. A field's value is a number, a `Bool`, a `String`, an `Option` of one, or a value of any type with `impl LogValue`, and a sink reads it as `LogData`. The sinks of `std/log` write ` user=42`. They put a value with a space, a quote or a control character in quotes with its escapes, so it cannot forge a field or a line. Fields add up: `let request = log.with("request", n)` serves a whole request.

## Tests and benchmarks

A `test` block sits beside the code it tests. `vyrn test` runs the root module's blocks; `vyrn run` and `vyrn build` check them and then strip them, so a shipped program contains none.

```vyrn
import { assert, assertEq } from "std/assert"

test "clamp holds the bounds" {
    assertEq(clamp(99, 0, 10), 10)
    assert(clamp(7, 0, 10) == 7)
}
```

- `assert` and `assertEq` are `std/assert`'s and exist only inside a `test` block.
- A test name is unique within its file. `vyrn test --name <substring>` selects tests.
- `mock(f, with)` and `calls(f)` of `std/test` are legal only inside a `test` block. `f` is the name of a declared function or of a method, `Users.find`, and not a value. A function that is generic or takes a function has a body for each use, so neither takes one.
- An annotation before a `test` block is a mark: an expression whose type implements `std/test`'s `TestMark`. `vyrn test` asks each marked block for its plan before any test runs, and the plan says whether, when and how often the block runs. `@Skip`, `@Retry`, `@Timeout` and the hooks `@BeforeAll`, `@BeforeEach`, `@AfterEach` and `@AfterAll` are records of `std/test`; a type of your own is a mark by one member, `mark`. Its fields may be computed, unlike those of other annotations: `@SkipIf { when: appOs() == "windows", reason: ".." }`.
- Only the root module's `test` and `bench` blocks are parsed and checked. An importer pays nothing for another module's tests, and a broken test fails only its own module.

A `bench` block is a body the timer runs. `vyrn bench` compiles it natively and reports the minimum, median and mean over many samples; `--check` runs each body once. `blackBox(x)` hides a value from the optimizer, so the measured work is not folded away.

```vyrn
bench "hash to 1000" {
    blackBox(hashTo(blackBox(1000)))
}
```

## Refusals at a glance

Each line is a program the compiler refuses, and the reason.

- A `match` that misses a variant: every case must be answered.
- An `if` expression with no `else`: every branch must yield a value.
- Arithmetic on two different number types: nothing widens by itself.
- A value used after it moved or was consumed: it has one owner.
- A `fork` of a call that does not wait, with a `modify` argument, through a function value, or inside a `region`: a task may outlive its forker, so it owns everything it holds.
- A `Scoped` value kept in module state, such as a `Task<T>` or a `Stream<T>`: it stays in the scope that made it.
- A constant that breaks a `where` clause: the type cannot hold it.
- A parameter with a default before one without: a call leaves out its last arguments only.
- A parameter's `where` clause that names a later or a `modify` parameter: it would not hold for the whole call.
- A value type such as `Index<xs>` inside another type than a result's `Option`, or on a field, or at a parameter over a name that is no `read` parameter written before it: only a parameter's, a result's or a `let`'s clause carries its rule.
- A write of a name a live `let` promise reads, where the compiler cannot prove the promise after it: nothing checks a value the write did not touch.
- A use of a map key the flow does not show the map holds, as after `m.remove(k)`: `m.has(k)` has no run-time check. The refusal sits at the write that dropped the atom, where one did, and names the use.
- A call whose argument the flow does not show sorted, by the order a fact clause names: a fact has no run-time check.
- A write that may break a fact a `let` promises: the promise holds at every write, and nothing checks a fact at run time.
- A check kept in a module the `proved` key of `vyrn.von` names: the project asked for none at run time there.
- Assignment to a binding without `mut`.
- `?` in a function whose result type does not implement `Fallible`, fails with a type the operand's failure is not assignable to, or must carry a `Unit` failure as a value.
- A `Stream` or `MustUse` value that is not disposed on every path.
- A heap value stored out of a `region`: it would dangle.
- A float `Map` key, or a user key type with no `Hashable`, written or implied, such as one that holds a float or a function.
- `==` on a type with no `Eq`, written or implied, such as a record that holds a function: nothing says when two are equal.
- `==`, `match` and JSON on an `any P`: which type it holds is for its members alone ([Values of any type behind a protocol](#values-of-any-type-behind-a-protocol)).
- A `gen fn` that reaches an effect: a build must be deterministic.
- A waiting call without `await`, and `await` before a call that does not wait: the mark shows where other code may run.
- A module-state initializer that waits: state is set before `main` runs.
- A module-state initializer that calls a function of its own module or reads later state.
- Two modules' exports of one name imported flat into one module.
- A function or type name declared twice. Every body is still checked, under each declaration, so one run prints every error.
- `x.m()` where two protocols declare `m` for the receiver: name one, `x::P.m()`.
- `T.f(..)` where no `impl T` declares `f`, and `x.f()` where `f` is static.
- `x.f()` where only a plain function `f` exists: write `f(x)`.
- `x.f()` where an `impl T` function and a visible protocol member both declare `f`: name one, `x::T.f()` or `x::P.f()`.
- An extern signature with a type the host boundary or C cannot carry.
- An exported C declaration, and one of a library the root project's `vyrn.von` does not name.
