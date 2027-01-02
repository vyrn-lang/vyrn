# std/json/decoder

The untyped half of `fromJson`, and the generator of the
typed half.

`jsonDecoders` writes the typed half per target type. What it writes reads
the source once through a `JsonReader` and decodes each value into its slot;
it builds no `Json` tree. It calls this module for the reader, `Issue`s,
paths and scalar decoders. Decoding accumulates: a decoder records its
failure and returns, and a composite constructs only when every part
succeeded. So every decoder returns an `Array<T>` of zero or one element;
empty means the issue is already recorded. `Option<T>` cannot serve: with
`T = Option<U>` it has no wire form. Every message is the canonical wording,
byte for byte. A refused document yields its `json.parse` Issue alone, and a
record's Issues follow its members' declaration order, whatever the
document's key order. Once a document has 1,000 Issues, the rest of its
arrays and maps is read for its grammar alone. A path and a message show a
long key or tag as `shownKey` does.

The tree accessors (`fieldsOf`, `fieldAt` and the rest) serve programs that
read a `Json` from `parseJson`.

## fieldsOf

```vyrn
fn fieldsOf(v: Json) -> Array<JsonField>
```

An object's fields in document order, or `[]` for anything else.

## itemsOf

```vyrn
fn itemsOf(v: Json) -> Array<Json>
```

An array's items, or `[]` for anything else.

## numText

```vyrn
fn numText(v: Json) -> String
```

A number's text as it was written, or `""` for anything else.

## hasField

```vyrn
fn hasField(fs: Array<JsonField>, key: String) -> Bool
```

Whether an object carries `key` at all (a present `null` is still present).

## fieldAt

```vyrn
fn fieldAt(fs: Array<JsonField>, key: String) -> Json
```

The value of `key`, or `JNull` when absent.

## elemAt

```vyrn
fn elemAt(items: Array<Json>, i: Int64) -> Json
```

Element `i`, or `JNull` when the index is past the end.

## tagOf

```vyrn
fn tagOf(v: Json) -> String
```

A bare string's content (the wire form of a union's record with no field),
or `""`. No record can be named `""`, so the sentinel cannot collide with a
real tag.

## pushType

```vyrn
fn pushType(iss: modify Array<Issue>, path: String, expected: String, found: String) -> Unit
```

`json.type`: `expected <what>, found <kind>`.

## pushLength

```vyrn
fn pushLength(iss: modify Array<Issue>, path: String, size: Int64, found: Int64) -> Unit
```

``json.type`` for an array of `found` elements where the type has `size`.

## pushMissing

```vyrn
fn pushMissing(iss: modify Array<Issue>, path: String, field: String) -> Unit
```

``json.missing``: `` missing required field `name` ``.

## indexPath

```vyrn
fn indexPath(parent: String, i: Int64) -> String
```

A path extended by an array index.

## pathAt

```vyrn
fn pathAt(path: String, seg: String, idx: Int64) -> String
```

The path of a value a decoder reads: `path` itself when `idx` is `-2`,
`path[idx]` for an element, `path.seg` for a member when `idx` is `-1`, and
`seg` as `keyPath` shows it for the entry of a map when `idx` is `-3`.
A decoder builds it only for an Issue or for its own members, so a value
that decodes builds no path.

Every record in an array copies the array's path, and a stranger chooses how deep
its arrays and maps nest. So a path of more than 1,000 bytes grows no more: what lies
below it has that path and an ellipsis.

## full

```vyrn
fn full(p: JsonReader, iss: Array<Issue>) -> Bool
```

Whether the document has caused as many Issues as one may, those of
`dropIssues` included. The elements and entries that follow are then read
past: a wrong one of 3 bytes causes an Issue for each member of its type.

## openDoc

```vyrn
fn openDoc(src: String) -> JsonReader
```

A reader over `src`.

## closeDoc

```vyrn
fn closeDoc(p: modify JsonReader) -> Array<Issue>
```

Ends a decode: `[]`, or the one `json.parse` Issue of a refused document.

## kindAt

```vyrn
fn kindAt(p: JsonReader) -> Int64
```

The kind of the value at the cursor, as `std/json/reader`'s `kindAt` names it.

## kindName

```vyrn
fn kindName(k: Int64) -> String
```

## expect

```vyrn
fn expect(p: modify JsonReader, path: String, seg: String, idx: Int64, iss: modify Array<Issue>, kind: Int64, what: String) -> Bool
```

Whether the value at the cursor is of `kind`, a `kindAt` kind. If it is
not, records `expected <what>, found <kind>` at the value's path (see
`pathAt`) and reads the value past.

## readNull

```vyrn
fn readNull(p: modify JsonReader) -> Bool
```

Reads a `null` at the cursor and answers whether there was one: the wire
form of an absent `Option`.

## readString

```vyrn
fn readString(p: modify JsonReader) -> String
```

## skipValue

```vyrn
fn skipValue(p: modify JsonReader) -> Unit
```

## enterObject

```vyrn
fn enterObject(p: modify JsonReader) -> Bool
```

## enterArray

```vyrn
fn enterArray(p: modify JsonReader) -> Bool
```

## readKey

```vyrn
fn readKey(p: modify JsonReader) -> String
```

## keyIs

```vyrn
fn keyIs(p: modify JsonReader, name: String) -> Bool
```

## nextMember

```vyrn
fn nextMember(p: modify JsonReader) -> Bool
```

## nextItem

```vyrn
fn nextItem(p: modify JsonReader) -> Bool
```

## keySet

```vyrn
fn keySet() -> JsonKeySet
```

## member

```vyrn
fn member(p: modify JsonReader, seen: Bool, key: String) -> Unit
```

Reads past the `:` after a record member's `key`, or refuses the key as a
duplicate when the member was `seen`.

## mapMember

```vyrn
fn mapMember(p: modify JsonReader, keys: modify JsonKeySet, key: String) -> Bool
```

Records `key` in `keys` and reads past the `:`, answering `true`; or
refuses the key as a duplicate and answers `false`.

## skipMember

```vyrn
fn skipMember(p: modify JsonReader, keys: modify JsonKeySet, key: String) -> Unit
```

Reads a member no field claims: an unknown field is ignored, but its key
may not repeat and its value must be JSON.

## tagAt

```vyrn
fn tagAt(p: modify JsonReader, key: String) -> String
```

The value of the member `key` of the object at the cursor, a string's text or
the number or keyword as written, and `""` if it has none. The cursor
stays, unless the document is refused on the way.

## pushTag

```vyrn
fn pushTag(p: modify JsonReader, iss: modify Array<Issue>, path: String, key: String, expected: String, tag: String) -> Unit
```

Records why the tag `tag`, as `tagAt` answers it, names no member of the union at
the cursor: the field `key` at `path` is missing or is none of `expected`.

## takeIssues

```vyrn
fn takeIssues(iss: modify Array<Issue>, base: Int64) -> Array<Issue>
```

Moves `iss[base..]` out, in order: a record puts its members' Issues back
in declaration order with `putIssues`.

## putIssues

```vyrn
fn putIssues(iss: modify Array<Issue>, late: modify Array<Issue>, a: Int64, b: Int64) -> Unit
```

Moves `late[a..b]`, end excluded, to the end of `iss`.

## dropIssues

```vyrn
fn dropIssues(p: modify JsonReader, iss: modify Array<Issue>, base: Int64) -> Unit
```

Removes `iss[base..]`, the Issues of a value another Issue stands for. They
still count for `full`: a small object can cause a thousand.

## dString

```vyrn
fn dString(p: modify JsonReader, path: String, seg: String, idx: Int64, iss: modify Array<Issue>) -> Array<String>
```

## dBool

```vyrn
fn dBool(p: modify JsonReader, path: String, seg: String, idx: Int64, iss: modify Array<Issue>) -> Array<Bool>
```

## dInt

```vyrn
fn dInt(p: modify JsonReader, path: String, seg: String, idx: Int64, iss: modify Array<Issue>, bits: Int64) -> Array<Int64>
```

A JSON integer-syntax number, exact, that fits `bits` bits. A fraction, an
exponent or a magnitude outside them is `expected integer`, never a rounded or
wrapped value.

## dUInt

```vyrn
fn dUInt(p: modify JsonReader, path: String, seg: String, idx: Int64, iss: modify Array<Issue>, bits: Int64) -> Array<UInt64>
```

[`dInt`](#dint) of an integer of at least 0, which may pass `Int64.max`.

## dFloat64

```vyrn
fn dFloat64(p: modify JsonReader, path: String, seg: String, idx: Int64, iss: modify Array<Issue>) -> Array<Float64>
```

A JSON number, rounded once: decimal to `Float64` to `Float32` rounds twice and
is wrong near a `Float32` tie. Integer syntax is accepted: `1` is `1.0`. A
number past the largest float is refused, because no JSON writes `inf` back.

## dFloat32

```vyrn
fn dFloat32(p: modify JsonReader, path: String, seg: String, idx: Int64, iss: modify Array<Issue>) -> Array<Float32>
```

## keyInt

```vyrn
fn keyInt(key: String, path: String, iss: modify Array<Issue>, bits: Int64) -> Array<Int64>
```

## keyUInt

```vyrn
fn keyUInt(key: String, path: String, iss: modify Array<Issue>, bits: Int64) -> Array<UInt64>
```

## keyBool

```vyrn
fn keyBool(key: String, path: String, iss: modify Array<Issue>) -> Array<Bool>
```

## keyString

```vyrn
fn keyString(key: String, path: String, iss: modify Array<Issue>) -> Array<String>
```

## jsonDecoders

```vyrn
fn jsonDecoders(t: TypeArg) -> Code
```

Writes the decoders `fromJson` calls: for each root, the entry that reads a
document into `Validation<T>`, and for each node, the function that decodes
the value at a reader's cursor into zero or one value. Generated source
cannot spell reserved names, so it writes `VyrnRt_` for `std/json`'s,
`VyrnRd_` for this module's, `VyrnVd_` for `std/validation`'s, `VyrnWp_` for a
`where` type's predicate and `VyrnWr_` for one rule of it.
