---
title: "JSON and validation"
description: "Write a value as JSON, read it back with every rule of its type checked, and use JSON Schemas."
group: "Programs"
order: 2
---

## Read and write {#json}

[jsonwork](../../guide/jsonwork.vyrn)

`toJson` and `fromJson` work on any record, union, array or map, and on types with a rule. `fromJson<Signup>` returns `Valid(value)`, or `Invalid(issues)` with all problems and the field each one belongs to.

| Vyrn | JSON |
| --- | --- |
| a record, a map with string keys | an object |
| an array | an array |
| an `Option` field that is `None` | the field is left out |
| a union case with fields | `{"Paid":{"seats":3}}` |
| a union case without fields | `"Free"` |

Fields of the JSON that the type does not have are ignored.

## A tag inside the object {#tag}

Many APIs write a union as `{"kind":"circle","r":2}`. A field whose type is one literal produces this form:

```vyrn
type Circle = { kind: "circle", r: Int64 }

type Square = { kind: "square", side: Int64 }

type Shape = Circle | Square
```

The field is filled in when a value is built, so `Circle(2)` has the `kind` `"circle"`.

## A JSON Schema from a type {#schema}

[schema](../../guide/schema.vyrn)

`jsonSchema<T>()` is the schema as text, for the documentation of an API or for a program in another language. `schemaOf<T>()` has the same facts as a record. Both are computed at compile time.

## A type from a JSON Schema {#import}

A schema file can be imported as a module of types:

```vyrn
import type { User, Port } from "./user.schema.json"
```

`minimum`, `maxLength` and `pattern` become rules of the type, and a field that is not required becomes an `Option`. A schema with a keyword that has no Vyrn equivalent is a compile error.

## JSON with no fixed shape {#any}

For a document whose shape is unknown, [std/json](/docs/std/json.html) has the type `Json`. [std/json5](/docs/std/json5.html) reads JSON with comments and trailing commas.

## Config files {#von}

VON is a data format with the syntax of Vyrn's literals. A file names its type, and it can contain comments:

```vyrn
import type { AppConfig } from "./config"

AppConfig {
    name: "shop",
    port: 8080,
}
```

The editor completes the fields of `AppConfig` and marks errors in the file. `import { document } from von("./app.von")`, with `von` from [std/content](/docs/std/content.html), makes the value available as `document` at compile time. `vyrn fmt --from-json app.json` converts a JSON file.
