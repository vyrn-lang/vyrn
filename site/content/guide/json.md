---
title: "JSON and validation"
description: "Write a value as JSON, read it back with every rule of its type checked, and use JSON Schemas."
group: "Programs"
order: 2
---

## Read and write {#json}

Records, unions, arrays and maps can be written as JSON and read from it:

[jsonwork](../../guide/jsonwork.vyrn)

1. `type Email` A rule, written as a pattern.
2. `fromJson<Signup>(text)` Reads the text and checks each field.
3. `Invalid(issues)` The problems, with the field each one belongs to.
4. `toJson(` The value as text.

| Vyrn | JSON |
| --- | --- |
| a record, a map with string, integer or `Bool` keys | an object |
| an array | an array |
| an `Option` field that is `None` | the field is left out |
| a union case with fields | `{"Paid":{"seats":3}}` |
| a union case without fields | `"Free"` |

Fields of the JSON that the type does not have are ignored. Once a document has 1,000 issues, the remaining elements of its arrays and maps are not checked.

The path of an issue says where the problem is:

| Place | Path |
| --- | --- |
| a field of an array element | `kids[1].name` |
| a map key that is empty or has a `.` or a `[` | `hosts["a.b"].port` |
| a map key of more than 64 bytes | its first 64 bytes and `…` |

## A tag inside the object {#tag}

Many APIs write a union as `{"kind":"circle","r":2}`. A field whose type is one literal produces this form:

```vyrn
type Circle = { kind: "circle", r: Int64 }

type Square = { kind: "square", side: Int64 }

type Shape = Circle | Square
```

The field is filled in when a value is built. `Circle(2)` has the kind `"circle"`.

## A JSON Schema from a type {#schema}

A [JSON Schema](https://json-schema.org) describes a type to a program in another language or to the readers of an API:

[schema](../../guide/schema.vyrn)

1. `jsonSchema<Port>()` The schema as text.
2. `schemaOf<Port>()` The same facts as a record.

Both are computed at compile time.

## A type from a JSON Schema {#import}

A schema file can be imported as a module of types:

```vyrn
import type { User, Port } from "./user.schema.json"
```

| In the schema | In the type |
| --- | --- |
| `minimum`, `maxLength`, `pattern` | a rule |
| `minItems` equal to `maxItems` | the length of an `Array<T, N>` |
| a field that is not required | an `Option` |
| a keyword with no Vyrn equivalent | a compile error |

## JSON with no fixed shape {#any}

For a document whose shape is unknown, [std/json](/docs/std/json.html) has the type `Json`. [std/json/json5](/docs/std/json/json5.html) reads JSON with comments and trailing commas.

## Config files {#von}

VON is a data format with the syntax of Vyrn's literals. A file names its type, and it can contain comments:

```vyrn
import type { AppConfig } from "./config"

AppConfig {
    name: "shop",
    port: 8080,
}
```

The editor completes the fields and marks errors in the file. A program reads it at compile time:

```vyrn
import { von } from "std/content"
import { document } from von("./app.von")
```

`document()` returns the value. A JSON file can be converted:

```sh
vyrn fmt --from-json app.json
```
