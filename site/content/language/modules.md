---
title: "Modules"
description: "Imports, exports, limits on who may import, packages, JSON Schema types, module state and build settings in Vyrn."
group: "Programs"
order: 1
---

## Import {#imports}

Each file is a module, and `export` makes a declaration visible to others.

| Import | Names |
| --- | --- |
| `import { hexEncode } from "std/encoding"` | a name of the standard library |
| `import { scale as scaled } from "./lib/mathutil"` | a name of a file, next to this one. `.vyrn` is added. |
| `import * as math from "std/math"` | all exports, as `math.name` |
| `import { parse } from "markdown"` | a package named under `dependencies` in `vyrn.json` |
| `import { pages } from "github:owner/repo@v1/file"` | a file of a repository. `gist:` and `https://` work too. |
| `import type { User } from "./user.schema.json"` | types from a JSON Schema |
| `import { squareOf } from squares()` | what a [generator](/language/generators.html) wrote |

- Refused are a name that the module does not export, a circle of imports, and two imports of one name. Rename one with `as`.
- An `impl` applies in the whole program.
- Only the main file has a `main`.
- `vyrn.lock` holds the address and the hash of each remote file. A file with another hash is refused. `--offline` loads nothing from the network.
- A file of a package can import only files of that package.

## Limit who may import {#audience}

- `export to "./editor", "std/web/pages" fn f()` allows only these modules to import `f`.
- `export module to "./editor"` as the first declaration does this for a whole file.
- The paths are read as in an `import`, and each has to exist.
- `vyrn doc` leaves such a name out, and an editor suggests it only where it is allowed.
- An `extern fn` cannot have such a limit.
- An import in generated code counts as written by the author of that text, as described under [Generators](/language/generators.html#authors).

## Types from a JSON Schema {#schema}

| In the schema | In Vyrn |
| --- | --- |
| limits, lengths, `pattern` | a `where` |
| `minItems` equal to `maxItems` | `Array<T, N>` |
| a field not in `required` | an `Option` |
| `const`, `enum` | a literal type, a union of them |
| `oneOf` with references or a tag | a union of records |
| an entry of `$defs` | a type that can be imported |

If Vyrn cannot express a part of the schema, the import is refused.

## State of a module {#state}

```vyrn
let limit = 3
let mut used = 0

fn take() -> Bool {
    if used < limit {
        used += 1
        return true
    }
    return false
}
```

- It lives as long as the program, and all functions of the module share it. Others need an exported function.
- It is set before `main`: first in the imported modules, then in the order of the file.
- A first value can use operators, built-in functions and functions of other modules. Functions of its own module, later names and waits are refused.

## Build settings {#settings}

`export setting` declares a constant that a build can change:

```vyrn
type Off = {}
type On = {}
type Switch = Off | On

export setting tracing: Switch = Off

export fn isTracing() -> Bool {
    return tracing == On
}
```

`--set ./app.tracing=On` or an entry in `vyrn.json` changes it.

- Its type is `Bool`, an integer, or a union of types without fields. The default is a literal or a member.
- Only its own module reads it.
- A value that the type does not have and an unknown setting are refused.
- If a condition is known while compiling, only the chosen branch of the `if` is kept. Both are still checked. Known are literals, settings, `let`s with such values, comparisons, `&&`, `||`, `!`, `match`, and functions with a single `return` of these.
- A call of a function that is empty after this is removed, with the arguments that only it uses. An argument with an effect is still computed.
