# std/packed

Packed fields: how a request to the host and its reply cross the boundary.

A field is its byte length in decimal, a colon and its bytes, so a field
holds any bytes and needs no escaping (compiler.md, Host waits).

## field

```vyrn
fn field(s: String) -> String
```

`s` as one packed field.

## packed

```vyrn
fn packed(head: String, body: consume Array<UInt8>) -> Array<UInt8>
```

The fields `head`, each packed already, and `body` as the last one.

## Fields

```vyrn
type Fields = { data: Array<UInt8>, spans: Array<Span> }
```

The fields of a packed reply.

## unpacked

```vyrn
fn unpacked(data: consume Array<UInt8>) -> Option<Fields>
```

The fields `data` packs, or `None` if it is not a list of fields.

## noFields

```vyrn
fn noFields() -> Fields
```

No fields.

## fieldCount

```vyrn
fn fieldCount(f: Fields) -> Int64
```

How many fields `f` has.

## fieldBytes

```vyrn
fn fieldBytes(f: Fields, k: Int64) -> Array<UInt8>
```

The bytes of field `k`, or an empty array if there is no such field.

## fieldText

```vyrn
fn fieldText(f: Fields, k: Int64) -> String
```

Field `k` as text, or "" if there is no such field or it is not UTF-8.
