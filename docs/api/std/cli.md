# std/cli

The command line is a record type, and `@cli` writes its parser and help.

```vyrn
import { cli } from "std/cli"

/// The port to listen on.
export type Port = Int64 where value > 0 && value <= 65535

@cli
export type Serve = { port: Port, verbose: Bool }
```

`@cli` on a record type writes beside it `parse<Name>(argv) ->
Validation<Name>` and `help<Name>() -> String`, exported when the record is.
The compiler knows nothing about command lines. The mapping is a rule over
the declaration:

| field type | surface | missing |
|---|---|---|
| `Bool` | `--verbose` | `false` |
| `Option<T>` | `--host <value>` | `None` |
| bare `T` | `--port <value>` | an `Issue` at path `port` |
| `Array<T>` | the positionals, at most one field | empty |

- The long name is the field name in kebab-case: `dryRun` is `--dry-run`.
- The short name is the first byte of the field name, taken in declaration
  order and skipped on collision. `-h` is reserved for `--help`.
  `@Opt { short: "H" }` on a field names its short letter instead, before
  any first byte is taken, and `@Opt { short: "" }` turns the short form off.
- An unknown option is an `Issue`.
- `T` is any type with an `impl Parse` (`std/parse`), or a refinement type
  over one. Its `parse` reads the text, and a refusal says what its `expects`
  does.
- A refinement type is validated by construction: `--port 99999` reaches
  `Port?(99999)`, and its `None` becomes an `Issue` worded from that type's
  `Schema`, so the parser and the program run one check.
- A `where` on the record or on one of its fields is checked by `validate` once
  every option is read, and its `Issue` is the one `validate` gives.
- An option's help text is the `///` on its field, or without one the `///`
  above its named type.
- `--help` is a question about argv, not a value in the record: ask it with
  `wantsHelp(argv)` before parsing.

Inspect the synthesized module with:  vyrn emit-gen <file>

## Opt

```vyrn
type Opt = { short: String }
```

The annotation that names a field's short letter, without its `-`.

## CliHit

```vyrn
type CliHit = { field: String, value: String }
```

One option seen in argv: the field it fills, and the text it carried (`""`
for a flag).

## CliRead

```vyrn
type CliRead = { hits: Array<CliHit>, free: Array<String>, issues: Array<Issue> }
```

What one walk of argv found: the options, the free arguments, and the
problems with the argv itself (unknown option, missing value). The generated
parser raises the problems with a value.

## wantsHelp

```vyrn
fn wantsHelp(argv: Array<String>) -> Bool
```

Whether `--help` or `-h` appears before a `--` terminator. Ask it before
parsing: a program asked for help has not given the required options.

## cli

```vyrn
fn cli(t: TypeCode, iface: ModuleInterface) -> Code
```

Writes `parse<Name>` and `help<Name>` for the record type it annotates.
