# The standard library

`std/` is Vyrn source. A program imports a module as `"std/<name>"`, and the compiler links it like any other module. `vyrn doc --std` writes the per-function reference to [docs/api](api/index.md); this page says what each module is for and how the runtime underneath fits together. The language itself is in [language.md](language.md).

## The runtime is Vyrn

The compiler emits WebAssembly, and everything that module needs at run time is Vyrn code in two std modules.

- `std/mem` holds the raw primitives: `load8`, `load32`, `load64`, `store8`, `store32`, `store64`, `copy`, `fill`, `memorySize`, `grow`, `heapBase`, `fieldAt`, the header loads and stores `load32At` to `store64At`, `trap`, and the host imports. Each function is an `intrinsic fn`, whose `effects` clause says what a call does: a load, a store, `copy`, `fill` and a host call trap, and `grow` allocates. The emitter lowers each call to one wasm instruction or one import call. An address is an `Int32`, because the target is wasm32.
- `std/runtime` stands on `std/mem` and holds the allocator, the arena, strings, arrays, the map, integer formatting, UTF-8 checks, the regular-expression runner, and every I/O builtin. The compiler links it into every program.
- Only `std/runtime` may import `std/mem`, and no user module may import either. The loader refuses the import.
- `std/c` copies the text a C library hands back and checks the text it is given. The compiler writes its calls around an `extern "name" fn` (language.md, C libraries), and no module may import it.
- Each builtin method is an `intrinsic fn` member of `impl T` in the home of `T`: the array ones (`push`, `pop`, `swapRemove`) in `std/arrays`, with the length clause a call assumes, `has`, `remove`, `keys`, `tally` and `tallyBytes` in `std/map`, `clz`, `ctz`, `popcount` and `sqrt` in the scalar homes, the lane methods in `std/simd` and `close` in `std/stream`. The compiler reads them from a table a test writes (`prelude::METHODS`), and a module that imports a home skips that block unread. `SmallArray<T, N>` and `Array<T, N>` have their own blocks there, whose header names the capacity.

An I/O intrinsic routes to a runtime function with the same name plus `V`: `std/io`'s `readLine` calls `readLineV`, and `std/fs`'s `readFile` calls `readFileV`. Some builtins route to ordinary std modules. A float rendered by `print` or `toString()` runs `std/num`'s `f64Str` or `f32Str`. `toJson` links `std/json`, and `fromJson` links `std/jsondec`. So one Vyrn source serves every engine, and the engines agree byte for byte.

Inside the runtime a `String` is an `Int32` address of an `Array<UInt8>` block: `Array.len`, `Array.cap`, then the bytes. No module outside the runtime holds an address. A `panic` in the runtime prints its trap line with no source site.

### Memory

The allocator is a segregated free list with four size classes per power of two, from 8 bytes to 2 GiB. A request rounds up to a multiple of eight, and a class wastes at most 25 percent. Every block has an eight-byte header whose second word is the class, so a literal carries only that word. `malloc` traps `out of memory` when a request cannot fit in wasm32 memory or `grow` refuses.

- `free` ignores a null pointer, which an empty `Array` is, and a block of class 0: an arena block, or a string literal, which the data segment lays out behind a class word of 0.
- A `region` block allocates from an arena. Arena blocks carry class 0, and `regionExit` frees the whole arena at the closing brace.
- An audited build counts live blocks at exit; the test suites use it to prove that every block is released exactly once.

When the compiler releases each value is the subject of [memory.md](memory.md).

### Maps

A `Map` is an insertion-ordered entry array with a power-of-two open-addressing index. A 64-bit integer key hashes with the SplitMix64 finalizer and compares by value. A `String`, a smaller integer, a `Bool` or a packed record hashes with FNV-1a and compares by bytes. Any other key stores its `Hashable` hash before its bytes; the emitted code calls the key's `hash` and `eq`, and the runtime probes by the stored hash.

### The host boundary

A program crosses to its host in three places.

| Boundary | Where it is used |
|---|---|
| `wasi_snapshot_preview1` imports (`fd_write`, `fd_read`, `path_open`, `clock_time_get`, `random_get`, `args_get` and the others) | All I/O. `std/mem` declares each with its WASI signature; the emitter drops the imports a program does not reach. |
| The `vyrn` import namespace | `extern fn` declarations. `export extern fn` functions go the other way, as module exports. |
| The `vyrn_gen` imports (`read`, `fetch`) | A `gen fn` running in the compiler reads files through the loader instead of WASI. An ordinary build lowers these to `unreachable` and removes their callers. |

`vyrn run` executes the module under an embedded wasmtime. `vyrn build` translates the same module to C with `wasm2c` and compiles it with `clang`, so a native binary is the same program. In a browser, `web/wasi-min.js` supplies the WASI imports and `web/vyrn-dom.js` applies view patches.

## Unsigned integers hold bits; Int64 counts

A std value is unsigned when four things hold. It is never negative by construction. No subtraction or decrement on it can cross zero: integer arithmetic and conversions wrap ([language.md](language.md)), so a crossing gives a silent wrong value, and an index check traps further on. It is a bit pattern or a table datum, not a quantity: a byte, a hash or checksum word, a bit set, a code point, a random state. Its width is the smallest that holds every value the code produces, so a SHA-1 word is a `UInt32` and wraps where the algorithm does.

A value stays `Int64` in every other case. A length, an index, an offset and a position stay `Int64`, because `.length` and indices are `Int64` and `i - 1` at zero must be `-1`. So do a quantity a caller does arithmetic on, a value with a `-1` sentinel, and a parameter that callers fill with `Int64` values. A value that becomes an index or a shift amount is never a `UInt64`: `vyrn_lower::elide` keeps no range for a `UInt64`, so the check stays in the binary. A narrower unsigned type keeps its range, and an unsigned division carries no overflow check.

## The prelude

The compiler injects these declarations into every program, so a file names them without an import:

| Declaration | Use |
|---|---|
| `Option<T>`, `Result<T, E>` | Absence and failure. |
| `Issue = { key, path, message }`, `Validation<T> = Valid(T) \| Invalid(Array<Issue>)` | Every problem at once, each with a translation key and a field path. |
| `Value`, `Template` | Tagged-template holes and `template"..."`. |
| `Schema` | What `schemaOf<T>()` answers. |
| `ModuleInterface`, `FnInfo`, `ParamInfo`, `TypeInfo`, `Origin`, `TypeNode`, `TypeMember` | What `moduleInterface(path)` answers in a generator. `TypeInfo.shape` is the declaration as a tree of nodes, and `TypeMember.doc` the `///` of a field or variant. |
| `VyrnNode` | What `vyrnModule(src)` and `vyrnType(src)` answer in a generator: a grammar rule, its byte range and its kids. Only generation names one, and it has no declaration, as `Token` has none. |
| `ModuleCode`, `FnCode`, `ParamCode`, `TypeCode` | What `moduleCode(path)` answers in a generator: the `ModuleInterface`, with each parameter type, return type (`None` for `Unit`), type declaration and shape node paired with itself as `Code`; `TypeCode.nodes[i]` is `info.shape[i]` as a `TypeArgNode`. |
| `TypeArg`, `TypeArgNode` | What `toJson`'s and `fromJson`'s generators receive: the checked types its call sites need, as one graph of nodes, each a `TypeNode` paired with its type as `Code`, and a `Result`'s or a union's node with the constructor of each case (`ctors`). |
| `ContractInfo`, `MemberInfo` | What `contractOf(Name)` answers in a generator. |

## Modules

### Text

| Module | Provides |
|---|---|
| `std/strings` | The `impl String` block: the methods `startsWith`, `endsWith`, `contains`, `slice`, `split`, `lines`, `splitWhitespace`, `substring`, `indexOf`, `lastIndexOf`, `trim`, `trimStart`, `trimEnd`, `trimAscii`, `toLower`, `toUpper`, `toAsciiLower`, `toAsciiUpper`, `toAsciiLowerFirst`, `toAsciiUpperFirst`, `replace`, `repeat`, `padStart`, `padEnd`, `editDistance`, `chars`, `charCount`, and the static `String.join(parts, sep)`, `String.fromBytesOr(bytes, fallback)` and `String.toHex(n)`. None needs an import: `s.trim()`. `s.slice(start, end) -> Result<String, SliceError>` refuses a cut inside a UTF-8 character, and `s.substring(start, end)` panics there; without `end` each runs to the end of `s`. `padStart(len)` and `padEnd(len)` fill with spaces, and `String.join(parts)` puts nothing between. Offsets are bytes. `trim`, `trimStart`, `trimEnd` and `splitWhitespace` take the Unicode White_Space scalars; `toUpper` and `toLower` apply Unicode case mapping with no language rule, from tables that `scripts/ucd.py` writes into `std/strings`. `toAsciiLower`, `toAsciiUpper` and `trimAscii` touch ASCII bytes only, for protocol text such as an HTTP token or a MIME type. |
| `std/text` | `decodeUtf8`, `utf8Width`, and `lineAt` and `colAt`, the 1-based line and column of a byte offset in an `Array<UInt8>`. It is the one statement of what UTF-8 admits, and `stringFromBytes` is the one way from bytes to a `String`. |
| `std/regex` | `compile(pattern) -> Result<Regex, String>`, `find`, `countMatches`, `replaceAll`, and `captures`, whose groups `capture` reads by number and `named` by name. Its language is `std/regex.syntax`, which `=~` reads too, so a pattern means one thing in both. A Thompson NFA that a search runs as a lazy DFA: linear time, leftmost-first matches, lazy repeats, counted repetition, code point classes with POSIX names and set operations, named and non-capturing groups, the flags `i`, `m` and `s`, lookahead and lookbehind nested to any depth, anchors and word boundaries, backreferences by number or name, atomic groups and possessive repeats; a refusal says its sentence from `std/regex.errors`. A pattern with an assertion runs one pass per lookaround body over the text, then the NFA: still linear. A pattern with a backreference, an atomic group or a possessive repeat backtracks from each offset, exponential in the worst case, and a search call traps past 1000000 steps and 1000 more per haystack byte. `=~` is the separate whole-string match compiled at build time. |
| `std/codecs` | Hex, base64 and percent encoding: `hexEncode`, `hexDecode`, `base64Encode`, `base64Decode`, `urlEncode`, `urlDecode`, and `hexEncodeBytes`, `hexDecodeBytes`, `base64EncodeBytes`, `base64DecodeBytes`, `base64UrlEncode` and `base64UrlDecode` for bytes that are not text. A decoder of text answers `None` for bytes that cannot be a `String`. |
| `std/scan` | A comment- and string-aware cursor over foreign text (CSS, ICU messages, templates, SDL) for generators. Offsets are bytes; `line` and `col` stay in step. |

### Numbers, time and randomness

| Module | Provides |
|---|---|
| `std/math` | `min`, `max` and `clamp` of any type with `Ord`; `abs` of an `Int64` or a `Float64` (`Int64` min saturates); `gcd`, `lcm`, `floorDiv` and `floorMod` on `Int64`. On `Float64`: `pi`, `trunc`, `floor`, `ceil`, `round`, `sin`, `cos`, `tan`, `asin`, `acos`, `atan`, `atan2`, `sinh`, `cosh`, `tanh`, `exp`, `expm1`, `log`, `log1p`, `log2`, `log10`, `pow`, `cbrt`, `hypot`, `isNaN` and `isFinite`. The rounding functions are exact and every other one is within 3 ulps at any finite argument; each states its own bound. |
| `std/bigint` | `BigInt`, an integer of any size with the operators of `Int64`: `BigInt.of(n)`, `BigInt.parse(s)`, `toInt64`, `toString`, `divide` (quotient and remainder at once), `pow` and `abs`. |
| `std/decimal` | `Decimal`, an exact decimal number for money: `Decimal.parse("19.99")`, `Decimal.scaled(cents, 2)`, `+`, `-`, `*` and comparisons that never round, `round(places, how)` and `divide(other, places, how)` with `HalfUp`, `HalfEven` or `Truncate`, and `toFixed(2)`. |
| `std/int64` | The static `Int64.parse(s) -> Option<Int64>`: an optional `-`, then decimal digits, all consumed. It needs no import. |
| `std/int32`, `std/uint32`, `std/uint64`, `std/float32`, `std/float64` | The homes of those types: their builtin methods. |
| `std/simd` | The home of `Simd<T, N>`, `N` numbers computed with at once: `lane`, `replaceLane`, `anyTrue` and `allTrue`. |
| `std/parse` | `protocol Parse`: `parse(s) -> Option<Self>` reads a whole text, and `expects()` names what it takes in a refusal. Every number type, `Bool`, `String`, `BigInt` and `Decimal` implement it, and a type of your own that does is an option of `std/cli` and a route parameter of `std/ui`. |
| `std/num` | `parseInt64`, `parseUInt64`, `parseFloat64`, `parseFloat32` (each an `Option`), each with a `Range` form that reads a byte range in place, `f64Str` and `f32Str` (the shortest text that reads back), `toFixed(x, places)`, and the bit views `float32Bits`, `float32FromBits`, `float64Bits` and `float64FromBits`. Parsing is correctly rounded, with no `strtod` underneath. |
| `std/time` | `now() -> Instant` (UTC milliseconds, before 1970 too) and `monotonic()`, both host effects, so a generator cannot call them. The rest is pure: `dateTime` and `civil` take an instant apart and `instantOf` puts one together, `addDays`, `addMonths`, `weekday`, `daysInMonth` and `dayNumber` compute with dates, `parseIso`, `parseDate`, `parseDateTime` and `parseHttp` read text and give `None` for a date the calendar does not have, and `format`, `formatIso`, `formatDate`, `formatDateTime` and `formatHttp` write it. |
| `std/zone` | `zone("Europe/Kyiv")` gives the clocks of an IANA time zone: `dateTime(i)` is what they show, `instantOf(t)` the instant they name, `offsetAt(i)` how far they are ahead, and `formatIso(i)` the timestamp with its offset. `zoneNames()` lists the names. The table of zones is in the module, so every machine and the browser give one answer. |
| `std/random` | `Rng`, `seededRng`, `nextInt`, `nextInRange`: SplitMix64 as a value, so a seeded run reproduces everywhere. `randomSeed()` is the one host effect. Not for secrets, which take `std/crypto`. |
| `std/sum` | `sum(xs)` adds an `Array<Float64>` exactly: the true sum rounded once to nearest-even, the same bits in any order. A separate module, so `std/math` importers do not compile it. |
| `std/narrow` | Storage formats: `Float16`, `BFloat16`, `Float8E4M3` and `Float8E5M2`, each with `toFloat32` and a rounding and a saturating narrowing (`toFloat16`, `toFloat16Sat`); `MxBlock<E>`, the OCP MX block of 32 elements in the format `E` (`E4M3`, `E5M2`, `E2M3`, `E3M2`, `E2M1` or `Fixed8`), built by `MxBlock<E4M3>.of(xs)`, and `NvFp4Block`, both read with `valueAt`; `packInt4` and `int4At`. Integer code over the `Float32` bit view. `Float16` has `+`, `-`, `*`, `/` and `==`; a value of another format is widened to compute. |
| `std/tile` | `mmaInt8` and `mmaUInt8`: an `Int32` 16x16 accumulator plus a 16x32 A tile times a 32x16 B tile of 8-bit integers, row-major, wrapping. The CPU oracle a GPU tile must equal bit for bit. |
| `std/hash` | `fnv1a`, `fnv1aStr` (non-cryptographic), `sha1` and `sha1Hex`, and `shaPadding` and `bigEndian`, the parts SHA-1 and SHA-256 share. Not for secrets. |

### Security

| Module | Provides |
|---|---|
| `std/crypto` | `randomBytes(n)` from the host's CSPRNG, which stops the program where the host has none. `sha256(data)`, and `hmac(key)`, whose hash is the one its type names: `let mut mac: Hmac<Sha256> = hmac(key)`. A type that implements `Hasher` (`start`, `update`, `finish`, `BLOCK`), as `Sha256` and `Sha1` do, is a hash `hmac` takes. `timingSafeEqual(a, b)` compares two secrets. |
| `std/password` | `hashPassword(password)`, `verifyPassword(password, stored)` and `needsRehash(stored, cost)`: Argon2id in the `$argon2id$..` text other libraries read and write. |
| `std/uuid` | `Uuid.random()` (version 4), `Uuid.ordered()` (version 7, sorted by the time it was made) and `Uuid.parse(text)`. A `Uuid` is a `String` in lower case. |
| `std/csrf` | `csrfToken(key, session, seconds)` and `csrfValid(key, session, token)`: tokens the server signs and does not store. |

### Collections and protocols

| Module | Provides |
|---|---|
| `std/arrays` | The `impl<T> Array<T>` methods `any`, `all`, `sortWith` (a comparator) and `sortBy` (a key of any type with `Ord`), both stable merge sorts, `slice(start, end)`, `insertAt(i, x)`, `removeAt(i)`, `reversed()`, `findIndex(p)`, `groupBy(key)` (a `Map` from each key to its elements, in order), and `includes(x)` and `indexOf(x)` where `T: Eq`; and std's impls of the prelude's constructor protocols for its own types and the prelude's `Validation`: `Mappable`, `Filterable` and `Foldable` for `Array` and `SmallArray`, `Zip`, `Chain` and `Traverse` for `Array`, and `Mappable` and `Zip` for `Validation`, which gathers the issues of both sides. None needs an import: `xs.map(f)`. |
| `std/inline` | `concat(a, b)` and `append(a, x)`: an `Array<T, N + M>` or an `Array<T, N + 1>` built by moving inline arrays and an element. The emitter writes `concat`, and `append` is `concat(a, [x])`. A separate module, so `std/arrays` users do not parse them. |
| `std/map` | The home of `Map`: `has`, `remove`, `keys`, `values`, `entries` (each a `MapEntry` with `key` and `value`), `tally` and `tallyBytes`, and `Mappable`, `Filterable` and `Foldable` over its values. |
| `std/set` | `Set<K>`, each value once in the order added, for any `K` with `Hashable`: `let s: Set<Int64> = [1, 2]`, `Set.of(xs)`, `add`, `remove`, `has`, `length`, `==`, `for k in s`, `toArray`, `union`, `intersection`, `difference` and `isSubsetOf`. `add` and `remove` state what `has` answers after them where `K: LawfulHash`, and `Key<s>` of `std/keys` is a value `s` holds. |
| `std/smallarray` | `SmallArray<T, N>`, an array whose first `N` elements lie in the value itself: `let xs: SmallArray<Int64, 4> = [1, 2]`, `push`, `pop`, `swapRemove`, `replace`, `[i]`, `length`, `==`, `for x in xs`, `map`, `filter`, `fold`, `toArray` and `intoArray`. The `push` past `N` elements moves them all to the heap. |
| `std/deque` | `Deque<T>`, a queue with two ends: `Deque.of(xs)`, `pushFront`, `pushBack`, `popFront`, `popBack`, `d[i]`, `length`, `==`, `for x in d`, `toArray` and `clear`. A push or a pop takes a constant number of steps on average. A pop moves half of the values if its end is empty, so it may allocate. |
| `std/heap` | `Heap<T>`, a priority queue of any `T` with `Ord`: `Heap.of(xs)`, `push`, `pop` (the smallest value, or `None`), `peek` (a copy of it), `length` and `clear`. |
| `std/font` | `Font.read(bytes)` reads a `.ttf`, an `.otf` or, by `index`, a font of a `.ttc`, and is `None` for bytes it cannot read. `glyph(ch)` is the glyph of a character, `draw(g, size)` a `Drawn` with how much of each pixel the glyph covers, `advance(g)` its width and `kern(a, b)` how much closer or farther two glyphs stand, both in units of which `perEm` are an em. It draws without hinting, colour or the axes of a variable font, and does not shape Arabic or Indic scripts. |
| `std/paragraph` | `Paragraph.of(text, font)` measures a text once, and `p.lines(width, size)` breaks it into lines by arithmetic alone, so one paragraph serves every width and every size. A `Line` is a byte range of the text and its width in pixels. Lines end where Chrome ends them with `line-break: strict` and `overflow-wrap: anywhere`; Thai, which has no spaces, is cut only where a line is full. |
| `std/window` | `Window.open(title, wide, high)` opens a window of the desktop through SDL 3, which a program looks for when it opens its first one, so a build needs no SDL. `window.show(pixels, wide)` shows a picture and `windowEvents()` waits for what happened: keys, text and input methods, the mouse, fingers, pens, scrolling, dropped files, gamepads (after `useGamepads()`), a new size or scale. `askFiles`, `askSave` and `askFolder` open the system's dialogs, whose answer is an event. `Tray.open` puts an icon with a menu in the system's tray. Also the clipboard, the pointer's shape, full screen and `isDark()`. Native programs and `vyrn run` only. |
| `std/draw` | `Canvas` draws boxes with round corners, outlines, shadows, pictures and text of `std/font` into an array of pixels. `page.paint(dev)` computes them on a device of `std/kernels`, and every device gives the same pixels. Lengths are in units and `begin` takes the pixels a unit has, so text is sharp on a dense screen. |
| `std/scene` | Draws triangles on a GPU into a window, or into pixels with `Renderer.hidden`. `renderer.pipeline(corner, color, style)` makes a pipeline of two functions of the program: `corner` places a corner of a triangle and `color` colors a pixel in it. `frame.draw(pipeline, corners, s)` hands the record `s`, arrays included, to both. A `DeviceArray` in `s` is read where the kernel left it. `renderer.patches(size, joins, corner, color)` draws small meshes by a mesh shader, or by corners on a GPU without. The style `sparse` skips patches with no triangle before a mesh shader starts, which is faster if fewer than one in ten has one. A check that fails in a shader stops the program at the next frame or two. `solid()` with `seeThrough`, `glowing`, `bothSides` and `onTop` is how a pipeline draws, `View` places points in space, and `pixel.dx(v)` is the slope of a value. `renderer.picture(pixels, across)` puts a picture on the GPU with its smaller levels, and `renderer.target(wide, high)` makes one to draw into with `frame.into`. `frame.intoAll` names up to four at once, for a pipeline with the style `layers`, and `ink(color).beside(second)` fills them. A shader reads both by `at` and `sharp`, as a field of `s`. `Renderer.of(gpu, window, 4, "on", true)` shows parts of a color above 1 brighter than white on a screen with HDR, up to `renderer.headroom()`. A program without Vulkan 1.2 gets a `SceneRefused`. Native programs and `vyrn run` only. |
| `std/png` | `readPng(bytes)` reads a PNG of any kind into pixels `0xAARRGGBB`, and `png(pixels, across)` writes one. A damaged file and one of more pixels than allowed are an `InflateError`. |
| `std/vector` | `Vec2`, `Vec3` and `Vec4` of `Float32` with `+`, `-`, `*` by a number, `times`, `dot`, `cross`, `length`, `unit` and `mix`, on the CPU, in a kernel and in a shader. |
| `std/desktop` | `app(title, view, css, fonts)` shows a `.vyx` component in a window and draws it anew after each event: hover, focus by Tab, text fields with a selection, the clipboard and input methods, checkboxes, forms and scrolling. A rule of `css` outside `std/style` is named, and no window opens. `AppPage` is the same app without a window: a test calls `click`, `write`, `key` and `scroll`, reads `words()` and `areas()`, and compares the pixels of `paint`. |
| `std/style` | `Sheet.read(chunks)` reads the part of CSS a desktop app draws, and `styleOf` gives an element its `Style`: the cascade, inheritance, `var()`, `calc()`, `min()`, `max()`, `@media`, flexbox, the box, borders, shadows, colours and text. It has no grid, `:has()`, `::before`, sibling selectors, transitions or animations; `refused` lists each such rule. |
| `std/layout` | Places the elements of a view by their styles: blocks, rows and columns of flexbox, absolute places, lines of text and scrolled boxes. |
| `std/log` | `logger(name)` gives a `Logger`: the levels `trace` to `error`, and `with(key, value)`, which adds a field to each line. `setLogging(level, sink)` chooses the lowest level and where the lines go: `Stderr`, `Stdout`, `LogFile` or any type with `impl LogSink`. The build setting `lowest` leaves the calls below a level out of the program. |
| `std/builtins` | What the built-in types can do: `Show`, `Hashable`, `Index`, `IndexStore`, `Iterate`, `Length`, `Add`, `Sub`, `Mul` and `Bytes` impls with `intrinsic fn` members. The compiler reads them from `prelude::BUILT_IN` and `prelude::KEYED`, and no module imports it. |
| `std/logic` | The logic's own types, whose values exist only in proofs: `Nat`, `Zero` or `Succ(n)`, which an integer literal builds through `FromNat`, and `List<T>`, `Nil` or `Cons(head, tail)`, with `append` and `reverse`. |
| `std/option` | The home of `Option`, which every program names without an import. `isSome(o)` and `isNone(o)` answer its variant, and need one. It implements `Mappable`, `Filterable`, `Foldable`, `Zip` and `Chain`, which need none. `payload(o)`, `prefix(xs, n)`, `suffix(xs, n)` and `update(xs, i, v)` are intrinsics only a clause calls: `isSome(value) ==> payload(value) == old(xs)[xs.length]`. |
| `std/result` | The home of `Result`, which every program names without an import. It implements `Mappable`, `Zip` and `Chain`, which need none. |
| `std/order` | Orders as types: `Asc<T, field..>`, `Desc<O>`, `Then<A, B>`, the `Order` bound and `Elem<O>`, the type an order compares. `before<O>(a, b)` compares under one, and `sorted<O>(xs)` and `strict<O>(xs)` answer whether `xs` is in order: a clause states them as facts. `sort`, `insertSorted`, `mergeSorted` and `dedupSorted` establish `sorted<O>` or `strict<O>` facts the flow proves, and `lowerBound` requires one. `sort` is a stable merge sort, linear on a sorted array, and the others are linear. A branch on `sorted<O>(xs)` states the fact too, so an array from outside is checked once and then searched. |
| `std/columns` | `@columns`, a generator annotation: the record type `T` it sits on gets `TColumns`, one array per field under a `where` rule of equal lengths, with `tColumns(capacity)`, `pushT(c, v)` (an in-place push onto every column) and `tAt(c, i)`. `c.f[i]` reads and writes one field in place, and a loop bounded by `c.f.length` indexes every column with no check. |
| `std/slots` | `Slots<T>` and `Handle<T>`: a generational slab. `insert`, `remove` (which hands the element back), `get`, `alive`, `count`, `capacity`, `handles`. `s[h]` and `s[h] = v` index it, `for x in s` visits the live elements, and `s.tryAt(h)` reads in place. A stale or foreign handle is dead, never plausible. |
| `std/stream` | `unfold(seed, step)` over a `Cursor` (`cursorGet`, `cursorSet`), the lazy combinators `take` and `merge`, and the impls of `Mappable` and `Filterable`: `s.map(f)`, `s.filter(keep)`. Each takes a stream and returns one the caller must dispose. |

### Data formats

| Module | Provides |
|---|---|
| `std/json` | The `Json` tree, `emit`, `emitPretty`, `jsonEq`, `sortKeys`. `j.tryField(k)` and `j[i]` read in place, and objects keep field order. A number is a `JsonNumber`, exact as written: build one with `JsonNumber.of(42)` or `JsonNumber.parse("1.50")`, read it with `toInt64`, `toFloat64` or `toString`. A program that only writes JSON links no parser. |
| `std/jsonread` | `parseJson`: strict JSON. Commas are required, trailing commas and duplicate keys are refused, and every error starts `line N, col M:`. The `JsonReader` functions it reads with are exported, so `fromJson` reads the same grammar. |
| `std/json5` | `parseJson5` into the same tree. There is no JSON5 writer. |
| `std/jsondec` | The untyped half of `fromJson`, and the tree accessors (`fieldsOf`, `fieldAt`, `itemsOf`) for a parsed `Json`. The compiler generates the typed half per target type; it reads the document once and builds no `Json` tree. |
| `std/von` | VON, Vyrn's literal grammar as a file format: `parseVon` (a `gen fn`, so a config error is a build error), `toVon`, `emitVon`, `jsonToVon`. |
| `std/storage` | `writeAtomic(path, content)`: a temp file renamed over the target, so a crash leaves the old file or the new one. `loadFile(path, decode)` answers `LoadResult<T> = Missing \| Corrupt(Array<Issue>) \| Loaded(T)`, and `loadFileOr(path, decode, other)` the value or `other`. |

### Programs

| Module | Provides |
|---|---|
| `std/args` | `cli()`, `cliOf(list)`, `flag`, `opt`, `positionals`, `rest`: four probes over the argument list. No spec, no help text. |
| `std/cli` | `@cli`, a generator annotation: the record type it sits on gets `parse<Name>(argv) -> Validation<Name>` and `help<Name>()`. A field is a `Bool` switch or any type that implements `Parse` (`std/parse`), `@Opt { short }` names a short flag, and each value is validated by its own type. |
| `std/bench` | The harness `vyrn bench` links; no program imports it. |
| `std/assert` | `panic(msg)`, and `assert(c)` and `assertEq(a, b)`, legal only in a `test` block. Each check fails the test with `assertion failed at line N`, the line of its call; `assertEq` adds both sides as `toString` renders them. |
| `std/io` | `print(x)`: `x` and a newline on standard output. `writeStdout(bytes)`: raw bytes there. `readLine()`: the next line of standard input, or `None` at the end. |
| `std/env` | `args()`, the program's arguments, and `env(name)`, an environment variable's value or `None`. An artifact for a page may call neither. |
| `std/dotenv` | `readEnvFile(path)` and `parseEnvFile(text)`: the variables a `.env` file sets, as a `Map<String, String>`, or a sentence with the number of the line that sets none. |
| `std/process` | `runCommand(Command.of(program, args))` starts a program and waits for its `CommandOutput` or a `CommandError`; the `Command` also holds its folder, variables and input. `stopSignal()` waits for Ctrl+C or SIGTERM. Both need the `process` capability, which a page's artifact lacks. `exit(code)` ends the program. |
| `std/fs` | `readFile`, `readFileBytes`, `writeFile`, `writeFileBytes`, `appendFile`, `appendFileBytes`, `copyFile`, `renameFile`, `removeFile` and `fsyncFile` for files, `createDir`, `removeDir`, `listDir` and `listDirKinds` for directories, and `fileInfo` and `exists` for either. Each but `exists` answers a `Result` whose error names the path. A generator reads through the loader's resolver, limited to the paths its caller passed. |
| `std/message` | `Request` and `Response`, what `vyrn serve` hands `handle` and `fetch` answers. `Response.text(code, contentType, body)` and `Response.bytes(..)` make one, `with(name, value)` adds a header line, `set(name, value)` replaces it, `header(name)` reads it and `bodyText()` reads the body as text. A content type and a header's value are a `HeaderValue`, which refuses a line's end, so neither adds a header of its own. The server alone writes the lines that frame a message, `Content-Length`, `Transfer-Encoding` and `Connection`: it leaves a handler's out. |
| `std/cookies` | `cookies(req)`, the cookies a request sends, and `cookie(name, value)`, a cookie whose `line()` is a `Set-Cookie` value: closed to scripts and to other sites unless a field says otherwise. |
| `std/forms` | `formOf(req)`, the form a request sends, URL-encoded or multipart: `form.field(name)` is a text field and `form.file(name)` an uploaded `FormFile` with its name, type and content. Anything else is a `NotForm`, whose `status` and `why` answer the client. A form holds at most 1,000 fields; `formWithin(req, most)` takes another limit. |
| `std/compress` | `compressed(req, response)` answers with zstd or gzip, as the client prefers, where the body is text of 1 KiB or more. |
| `std/deflate` | `gzip` and `gunzip(data, most)`, `deflate` and `inflate(data, most)` turn bytes into bytes, and `crc32` is their checksum. `most` bounds what a small input may grow to. |
| `std/zstd` | `zstd` and `unzstd(data, most)` turn bytes into bytes in the format of the `zstd` program, and `xxh64` is its checksum. It makes text smaller than gzip does. |
| `std/metrics` | Counters, gauges and histograms with labels (`countOne`, `countBy`, `setGauge`, `observe`, `describeMetric`). `metricsPage()` answers with them and the server's own numbers in the text form Prometheus reads. |
| `std/answer` | `serveStream(s)` answers the running request with a stream of text; `std/live`'s `sse` and `ws` call it. |
| `std/serve` | `serve(handler, at)` answers HTTP/1.1 and WebSocket connections with `handler`, a `fn(Request) -> Response`, until Ctrl+C or SIGTERM, then answers the requests it has and returns 0; `serveWithin` takes `Limits` of the program's own, such as a larger body for uploads; `serveArgs(handler)` reads `--port`, `--host` and `--max-body`. `serverStats()` counts connections, answers and the time handlers took. `clientAddress()` answers a handler or a `ws` function the host and port its client connected from, a proxy's behind a proxy. A trap in one request answers 500 and the server runs on. `std/http1` holds the wire format. |
| `std/net` | Sockets for protocols std does not speak: `Connection` and `Listener` for TCP and Unix sockets, `Datagrams` for UDP, and `lookupHost(name)`. Each operation waits while the host runs other tasks and answers a `Result<_, NetError>`; a release closes the socket. It needs the `socket` capability, which a page's artifact lacks. |
| `std/tls` | `TlsConnection.open(host, port)` speaks TLS to a server, and `TlsConnection.over(connection, host, roots)` starts it on a `Connection` that is open, for protocols that begin in the clear. It reads and writes as a `Connection` does. A certificate that does not verify is `NotTrusted`; `roots`, PEM certificates, stand in for the web's. |
| `std/fetch` | `fetch(req)` sends a `FetchRequest` and waits for the `Response` or a `FetchError`; `fetchText(url)` is the body of a `GET`. Both follow up to twenty redirects, and leave credentials out at another origin; `fetchOnce(req)` hands a redirect out. A cancelled fetch is aborted, and `timeout` is the limit on time and size, which a request has none of. Each cookie an answer sets is a `set-cookie` line of it, but in a page. In a page the browser sends the request; elsewhere `std/httpclient` speaks HTTP/1.1 over `std/net` and `std/tls` and keeps up to 64 connections, each for a minute, for the next request to their origin. A request a server drops with a connection it had kept goes again on a new one, but for a `POST` or a `PATCH`, which may have been carried out. |
| `std/task` | `sleep(ms)` waits `ms` milliseconds while the host runs other tasks. A function that calls it waits, and each call is marked `await` (language.md, Waiting). `join(t)` waits for a task `fork` started and `cancel(t)` ends it; `both`, `race`, `timeout`, `joinAll` and `Group` wait for several tasks at once (language.md, Tasks and Running calls at once). `awaitBell(b)` waits until another task calls `ringBell(b)`. |
| `std/permit` | `permits(n)` limits how many tasks do one thing at once: `await p.take()` waits its turn for a `Permit`, in the order the tasks asked, and the permit's release lets the next one in. |
| `std/par` | `parMap`, `parFilter`, `parRuns`, `parReduce` and `par` run functions on CPU threads with the results of a sequential run (language.md, Running on several threads). |
| `std/kernels` | The protocol `Kernels`, a device that computes arrays: `dev.fill(n, f)` is the array of `f(0)` to `f(n - 1)`, `dev.map(xs, f)` that of `f` of each element, and `dev.reduce(xs, zero, f)` folds `xs`, each the same on every device. `reduce` folds each run of 256 elements, then `zero` and the runs' answers in order, so a rounding `f` has one answer, which is not the fold from left to right. `dev.keep(n, f)` is a `fill` whose array, a `DeviceArray`, stays on the device, `dev.send(xs)` puts an array there, and `dev.reduceKept(xs, zero, f)` folds one. The device's kernels read it with no copy; `a[i]`, `copy` and `toArray` elsewhere copy it back once. `parallel i in dev.lanes(n) { .. }` is a loop whose turns run at once on the device ([Parallel loops](language.md#parallel-loops)). `Cpu.threads()` is the CPU as one, where a `DeviceArray` is an array. |
| `std/gpu` | `Gpu.open()` is the machine's GPU for kernels of integers, or `None`; `Gpu.open<Float32>()` one that also computes `Float32` as the CPU does, and `Float16` or `(Float32, Float16)` can stand in its place. `Gpu.open() ?? Cpu.threads()` picks at run time. `Gpu.all()` lists each GPU, `gpu.info()` is its name, kind, memory and limits, `DeviceGroup.of(gpus)` (`std/kernels`) shares each kernel among them, and `dev.start(n, f)` returns while the GPU works; `finish()` waits. `f` is a kernel or is refused: it holds integers, `Bool`, records of them and `read` arrays of either, allocates nothing and ends. |

### Databases and stores

A program makes one value of a database, such as `Postgres.at(address)`, and shares it: it holds a pool of connections, connects at the first query, and lets other tasks run while a query waits.

| Module | What it holds |
| --- | --- |
| `std/sql` | `sql"SELECT .. WHERE id = \{id}"` is a `SqlQuery` whose holes reach the database as values, never as SQL. `rows.records<User>()`, `first`, `values` and `value` read the answer as types, `@row` before a record says how a row becomes one, and `listed` and `sqlName` write a list and a name. A query is one statement, and its holes are its only values. |
| `std/sqlite` | `Sqlite.open(path)`, a database in a file, through the C library `sqlite3`, or `winsqlite3`, a part of Windows, on Windows. A query holds the thread while it runs. |
| `std/postgres` | `Postgres.at("postgres://user:password@host/name")`: `query(q)` and `transaction(work)`, where a transaction inside another can fail alone. It prepares each statement once per connection. |
| `std/mysql` | `MySql.at("mysql://user:password@host/name")` for MySQL and MariaDB, with the same two calls. |
| `std/redis` | `Redis.at("redis://host")` for Redis and Valkey: `get`, `set`, `increment` and others, `command(parts)` for any command, `pipeline(commands)` to send many and wait once, `together(commands)` to run them as one step, and `subscribe(channels)`. What several tasks ask for at one time leaves together on one connection; a command that may wait at the server, such as `BLPOP`, gets its own. |
| `std/s3` | `S3.at(bucket, keys, zone, endpoint)` for S3 and stores that speak its protocol: `get`, `put`, `info`, `delete` and `list`, and `link(key, seconds)`, an address that anyone reads the file at for a while. |

A connection to another machine is encrypted and its certificate verified, unless the address says otherwise. One to this machine is not.

### Generators for the web and for services

Each of these is a library of `gen fn`s. The compiler knows none of their domains.

| Module | Provides |
|---|---|
| `std/html` | The view tree (`el`, `text`, `cls`, `attr`, `on`, `keyed`, `withAttr`, `empty`), `toHtmlString` and `document`. Text is escaped; a bad tag or attribute name is refused. |
| `std/htmljson` | `htmlJson`, a view tree as the JSON `web/vyrn-dom.js` builds. |
| `std/htmldiff` | `diff`, which yields the `PatchOp` list that takes one view tree to another and `web/vyrn-dom.js` applies, as the JSON `patchJson` writes. |
| `std/vyx` | `components(dir)` compiles `.vyx` single-file components (a `<script>` of Vyrn, a `<template>` and a scoped `<style>`) into view functions, and `vyxCss()` into their scoped rules. `componentsWith(dir, kit)` lets them call the components of a second folder, whose `theme.json` checks the classes of both. A script that imports a folder as a namespace, `import * as base from components("std/components")`, calls its components as `<base.Tabs>`, so a component may wrap one of its own name. `std/vyx.syntax` states the format and `std/vyx.errors` its sentences. `vyxParseTemplate` gives a generator the parsed `<template>`, and `componentApi` the props of a file, each with the `///` lines above it, and its slots. |
| `std/event` | What a DOM event hands its handler (`MouseEvent`, `KeyEvent`, `InputEvent`, `SubmitEvent`), and for each kind a constructor of its `EventHandler`. |
| `std/viewstate` | The state of each copy of a component between renders, which the module `std/vyx` writes for a `state` block keeps here. |
| `std/dom` | The client half of a mounted view: `patchView`, `mountedView`, `fireEvent` and `subscribeTo`, which a client exports, `every` and `keydown` for what the page hears beside its elements, and `stopEvent` and `preventDefault` for an event's code. |
| `std/attr` | `AttrText`, what a bound `.vyx` attribute may hold (`None` leaves the attribute out), and `adorn`, which puts a caller's attributes on a component's root. |
| `std/components` | Headless components for `componentsWith(dir, "std/components")`: `Tabs`, `TabPane`, `Collapsible`, `CodeBlock`, `CopyButton`, `Breadcrumb`, `NavTree`, `NavLabel`, `Pager`, `Toc`, `Menu`, `MenuItem`, `Submenu`, `ContextMenu`, `Menubar`, `NavMenu`, `NavMenuLink`, `NavMenuPanel`, `HoverCard`, `Carousel`, `Splitter`, `CheckTree`, `CheckRows`, `CommandPalette`, `CommandGroup`, `CommandItem`, `Dialog`, `DialogButton`, `RadioGroup`, `CheckboxGroup`, `Picker`, `TagsInput`, `Calendar`, `Toasts`, `Toast`, `TipButton` and `ThemeButton`, with the records they take. They work without a script; `web/vyrn-ui.js` adds arrow keys, copying, the current section and the theme choice. |
| `std/ui` | `pages(dir)` turns a routes directory into `route(req) -> Response` with a typed URL helper per route, and serves its `.vyx` modules' scoped rules at `/vyx.css`. A page module exports what the `Page` contract allows: `head`, `data` (`Query` or `Lazy`), `Params`, `paths`. `pagesWith(dir, own, kit)` lets every page and layout call the components of the folder `own`, then those of the folder `kit`, whose `theme.json` checks the classes of them all. `pagesStatic(dir)` adds `pagePaths()`, the path of every page, and refuses a dynamic page that lists none. |
| `std/content` | `from von(path)` loads a VON document as a value of the record type its header names, checked with its `where` clauses. `from content(dir, module, header)` loads every Markdown file under `dir` as a `ContentPage<header>`: its path, its typed header, and its sections in order. A header is one field a line between `---` lines, and an error in one is reported at its line. |
| `std/static` | `writeStatic(site, dir)` writes the pages of a router, their data, the files the router serves to them (such as `/vyx.css`), a site's other files, a document at each address that moved and its `sitemap.xml` for a host that only serves files, with every address relative. What the pages load goes to `assets/<version>/`, where the version is a hash of all of it, so a page and its styles and scripts are always of one version. It returns each broken link, each move from a page or to none, missing element, and title or description two pages share. |
| `std/tw` | `tw("theme.json")` generates the utility stylesheet and the `Tw` class type, so a misspelled class is a compile error. |
| `std/icons` | `icons(collection, names)` generates one function per glyph from an Iconify collection pinned in the lock. A misspelled glyph fails the build with the nearest name. |
| `std/i18n` | `i18n(dir)` reads every `<locale>.json`, checks that the locales agree, compiles each message, Unicode MessageFormat 2 read by `std/i18n.syntax`, to a function, and exports `Locale`, `TransKey` (a finite string type) and `t`. |
| `std/rpc` | Typed RPC from a module of procedures: `rpc(dir)`, `client(dir)`, `clientInProcess(dir)`, and the single-module forms `rpcServer`, `rpcClient`, `rpcInProcess`. A rejection carries its `Issue`s. |
| `std/http` | Hand-written REST routes over the same procedures: `http(module)`, `GET`, `POST`, `PUT`, `PATCH`, `DELETE`. |
| `std/live` | Streams mounted beside those routes: server-sent events (`sse`) and WebSockets (`ws`). A module of its own, so a program with routes alone loads no run queue. |
| `std/websocket` | The client a `ws` function talks with: `await client.receive()` answers its next `TextMessage` or `BytesMessage`, `None` once it left; `await client.send(m)`, `sendText(s)` and `close(code)`. `client.subscribe(topic)` hears a topic, `publishTo(topic, m)` reaches every client that hears it, `client.publish(topic, m)` every other one. |
| `std/wsclient` | `await connectWebSocket(url, headers)` opens a `ws://` or `wss://` WebSocket and answers the same `WebSocket`, or a `FetchError`. It keeps the program running until it closes. It runs over `std/net`, so a page's artifact cannot hold it. |
| `std/connect` | `connectServer` and `connectClient`: Connect's unary JSON protocol over HTTP/1. |
| `std/openapi` | `openapi(contract)`: an OpenAPI 3.1 document of the procedures. |
| `std/graphql` | `sdl(contract)` writes the SDL; `graphqlServer` executes queries against the procedures. A query is read by `std/graphql.syntax`, at run time, and refused with its sentence from `std/graphql.errors`. |

### Generator support

| Module | Provides |
|---|---|
| `std/contract` | `checkContract(iface, contractOf(Name))` and the member queries, returning `Issue`s. |
| `std/code` | `join(xs, sep)`: the one list form a code quote takes. |
| `std/diag` | `report` and `reportHere`: a generator's diagnostic at a file and line it read, as `Code`. |
| `std/grammar` | The language of a `.syntax` file, `std/syntax.syntax`, which the editor reads grammar files through; it exports to its companion how a grammar names its rules, and the companion gives a grammar file its refusals, rule definition, hover and completion. |
| `std/syntax` | `syntax(path)`: the generator import that writes a parser from a `.syntax` grammar, with its `Row` union and a typed tree, and `SyntaxError<R>`, what the parser refuses with. `syntaxReport(path)` writes, from the same grammar, a `gen fn report<Start>(path)` per start rule that reports each refusal of a file in the sentences of `<stem>.errors/en.json` beside the grammar. |
| `std/syntaxreport` | `syntaxSentence(row, catalogue)`: the sentence of a refusal's row in a grammar's catalogue, which the modules `syntaxReport` writes call; `SyntaxRow` and `SyntaxHole`, a row as text. |
| `std/embed` | `embedFile(path)`: a file's text as a constant, `embedded()`, read while the program compiles. |
| `std/htmlspec` | `htmlSpec()`: HTML's elements, attributes and content models, typed from the data file `std/htmlspec.json`. |
| `std/hints` | Per-project rule levels and per-line waivers for checking libraries. |
| `std/vyx-hints` | Accessibility, security and performance rules for `.vyx` files, reported through `std/hints`. `vyxHintsWith(dir, kit)` follows calls into a shared folder. |
| `std/theme` | `theme("./ui.json")`: a type per axis of a design system, such as `Color`, and its stylesheet, from one data file. A colour pair the file calls readable is held to its contrast in both schemes. |
| `std/uikit` | Styled components for `componentsWith(dir, "std/uikit")`: `Button`, `Badge`, `Alert`, `Toasts`, `Toast`, `Card`, `Field`, `Input`, `Textarea`, `Select`, `Listbox`, `Picker`, `Combobox`, `TagsInput`, `PinInput`, `Rating`, `NumberInput`, `DateInput`, `DatePicker`, `DateRange`, `Calendar`, `TimeInput`, `ColorInput`, `Checkbox`, `CheckboxGroup`, `RadioGroup`, `Group`, `Notes`, `Slider`, `FileInput`, `Avatar`, `User`, `Kbd`, `Progress`, `Skeleton`, `Table`, `Timeline`, `Steps`, `Pagination`, `Popover`, `TipButton`, `Dialog`, `DialogButton`, `Drawer`, `Menu`, `MenuItem`, `Submenu`, `ContextMenu`, `Menubar`, `NavMenu`, `NavMenuLink`, `NavMenuPanel`, `HoverCard`, `Carousel`, `Splitter`, `CheckTree`, `CommandPalette`, `CommandGroup`, `CommandItem`, `Tabs`, `TabPane`, `Accordion`, `Collapsible`, `Separator`, `Empty`, over the theme `std/uikit/ui.json`. A project with its own colours copies the folder and edits that file. |
| `std/codekit` | Components for code and files, for `componentsWith(dir, "std/codekit")`: `Code`, `Diff`, `Patch`, `Markdown`, `FileTree`, `FileIcon`, over the palettes in `std/codekit/code.json` and the icons in `std/codekit/files.json`. |
| `std/highlight` | Colours source code, in the program or while it compiles: `inksOf(languages(), "rust", src)`. Each language is one JSON file, read by `languagesIn(dir)`. |
| `std/markdown` | `markdownHtml(text, look)`: CommonMark and GitHub's tables, task lists and struck text as HTML that is safe to put on a page. `markdownBlocks` answers block by block, for a text that is still arriving. |
| `std/textdiff` | `fileDiff(name, before, after)` compares two texts by line, `wordMarks` by word, and `patchText` and `patchFiles` write and read what `git diff` prints. |
| `std/imports` | `importBlock`: the `import` lines of a generated module, one per module that declares a type it uses. |
| `std/symbolmap` | The symbol map a generated module exports: each symbol's source declaration, as JSON for tools. |
