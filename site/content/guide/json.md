---
title: "JSON and validation"
description: "`toJson` writes a value, and `fromJson` reads one and checks every rule of its type. The type is the only schema you write."
group: "Programs"
order: 2
---

## Read and write {#json}

[jsonwork](../../guide/jsonwork.vyrn)

You write no encoder. The compiler makes one from the type:

- A record is an object, a map is an object, and an array is an array.
- An `Option` field that is `None` is left out.
- A union is `{"Paid":{"seats":3}}`, and a case with no fields is just `"Free"`.

`fromJson<Signup>` gives `Valid(value)` or `Invalid(issues)`. It reports every problem, each with the path of the field. It ignores fields the type does not have.

## A tag inside the object {#tag}

Many APIs write `{"kind":"circle","r":2}`. Give each record a field with one literal as its type, and the union reads and writes that form:

```vyrn
type Circle = { kind: "circle", r: Int64 }

type Square = { kind: "square", side: Int64 }

type Shape = Circle | Square
```

`Circle(2)` fills in `kind` by itself.

## A JSON Schema from a type {#schema}

`jsonSchema<T>()` gives the JSON Schema of a type, for an API's documentation or another language.

[schema](../../guide/schema.vyrn)

## A type from a JSON Schema {#import}

When the schema comes from somebody else, import the type from it:

```vyrn
import type { User, Port } from "./user.schema.json"
```

`minimum`, `maxLength` and `pattern` become rules, and a field that is not required becomes an `Option`. The compiler refuses a schema it cannot express, so no rule gets lost.

## JSON with no fixed shape {#any}

`std/json` has the type `Json` for a document you know nothing about. See [std/json](/docs/std/json.html). `std/json5` reads files with comments.

## Config files {#von}

VON is JSON's counterpart for files people write. It has comments, looks like Vyrn's own literals, and names its type, so the editor completes the fields and marks mistakes:

```vyrn
import type { AppConfig } from "./config"

AppConfig {
    name: "shop",
    port: 8080,
}
```

`import { document } from von("./app.von")` with `von` from [std/content](/docs/std/content.html) loads it while the program compiles. `vyrn fmt --from-json app.json` turns a JSON file into one.
