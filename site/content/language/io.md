---
title: "Input and output"
description: "The calls for text, files, JSON and logs in Vyrn with their result types, and where each of them is imported from."
group: "Programs"
order: 5
---

## Text and process {#process}

| Call | Module | Result |
| --- | --- | --- |
| `print(x)` | `std/io` | writes `x` and a line break |
| `writeStdout(bytes)` | `std/io` | writes bytes |
| `readLine()` | `std/io` | `Option<String>`, `None` at the end |
| `args()` | `std/env` | the arguments after the name of the program |
| `env(name)` | `std/env` | `Option<String>` |
| `exit(code)` | `std/process` | ends the program. What was printed is written first. |

## Files {#files}

- The calls are in `std/files`.
- Each returns a `Result` with a `FileError`, except `exists`.
- A path is absolute, or starts at the working directory.
- If the program runs with `--dir folder`, a path outside the folder is an `OutsideFolder` error.

| Call | In `Ok` |
| --- | --- |
| `readFile(p)`, `readFileBytes(p)` | a `String`, an `Array<UInt8>` |
| `writeFile(p, b)` | `b` is text or bytes. It replaces the old content. |
| `appendFile(p, b)` | writes at the end, and creates a missing file |
| `copyFile(a, b)`, `renameFile(a, b)`, `fsyncFile(p)` | |
| `removeFile(p)`, `removeDir(p)` | `false` if nothing was there. A directory has to be empty. |
| `createDir(p)` | also creates missing parents. `false` if it was there. |
| `fileInfo(p)` | `isDir`, `size` and `modifiedMs` |
| `listDir(p)` | names and whether each is a directory, sorted by name |
| `exists(p)` | a `Bool`, without `Result` |

- `std/files/safe-writes` writes a file completely or not at all:
- `writeAtomic(path, text)`.
- Its `loadFile` returns `Missing`, `Unreadable`, `Corrupt` or `Loaded`.

## JSON {#json}

| Call | Result |
| --- | --- |
| `toJson(x)` | a `String` without spaces, fields in the order of the type |
| `fromJson<T>(s)` | `Validation<T>`: the value, or all problems with their paths |
| `validate<T>(v)` | `Validation<T>`: `v` as a `T`, or all broken rules |
| `checkRules<T>(v)` | each rule, and whether it holds. `None` if an earlier one failed first. |
| `rulesOf<T>()` | each rule, without a value |

- A field with `None` is left out. Unknown fields are ignored.
- A member of a union is `{"Circle":{..}}`, or `"Empty"` if it has no fields. If a field holds a different literal in each member, such as `kind`, the record stands alone.
- An `Array<T, N>` takes exactly `N` elements.

## Logs {#logs}

```vyrn
import { Debug, logger, setLogging, Stdout } from "std/log"

fn main() -> Int64 {
    setLogging(Debug, Stdout)
    let log = logger("shop").with("user", 42)
    log.info("order received")
    return 0
}
```

- The levels are `trace`, `debug`, `info`, `warn` and `error`. A program starts with `Info` and `Stderr`.
- `setLogging` applies to the whole program, and the last call counts.
- A sink is `Stderr`, `Stdout`, `LogFile { path: .. }` or a type with `LogSink`.
- `with` adds a field to each line: a number, a `Bool`, a `String`, an `Option` of these, or a type with `LogValue`.
- Values with spaces, quotes or control characters are written in quotes, so that they cannot imitate a line.

## Servers {#servers}

- `vyrn serve` runs a program with `fn handle(req: Request) -> Response`.
- `vyrn build` makes a server of one without a `main`.
- A `main` starts one with `await serve(handle, at)` of `std/web/server`.
- `Request` and `Response` are records of `std/http`.
- Names of request headers are in lower case.
- The headers of a response are a list, so a name can appear twice.
