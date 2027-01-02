---
title: "Projects and dependencies"
description: "The `vyrn.json` file: dependencies, tool versions, C libraries, and the split into server and browser code."
group: "Workspace"
order: 1
---

## Start one {#manifest}

A single file needs no project. For a larger program, `vyrn new shop` creates a directory with a first file and this `vyrn.json`:

```json
{
    "name": "shop",
    "main": "src/main.vyrn",
    "dependencies": {}
}
```

`main` is the file that commands such as `vyrn run` use if no file is named.

## Add a dependency {#deps}

A dependency is a file on GitHub or at any `https:` address. There is no package registry.

```sh
vyrn add github:owner/repo@v1.2.0/src/parse.vyrn
```

The command downloads the file, adds it to `vyrn.json` and records its hash in `vyrn.lock`.

The import uses the name of the file, or the one you set with `--name`:

```vyrn
import { parse } from "parse"
```

Commit `vyrn.lock`. If a downloaded file does not match its hash, the build stops. [Explore](/explore.html) lists packages.

## Update {#update}

`vyrn update` looks up all dependencies again and records their new versions, and `vyrn update parse` does this for one. No other command changes a recorded version.

## Build with no network {#vendor}

`vyrn vendor` copies all dependencies into `vyrn_vendor/`. If you commit this directory, the project can be built after a dependency has been deleted from its server.

`--offline` turns a build that needs the network into an error.

## Choose build settings {#settings}

A module can declare a setting, a constant that a build may change:

```vyrn
export setting pageSize: Int64 = 20
```

The type is `Bool`, an integer, or a union of types with no fields. The value after `=` is the default.

`--set` changes it for one command. The name starts with the module, as an import of it does:

```sh
vyrn build src/main.vyrn --set src/shop.pageSize=50
```

`vyrn.json` changes it for every command. The values under `build` count only when you build the program:

```json
"settings": { "std/log.lowest": "Debug" },
"build": { "settings": { "std/log.lowest": "Warn" } }
```

Only the `vyrn.json` of the project you build counts, not the one of a dependency. A name or a value that does not exist is an error.

Code behind an `if` that a setting makes false is not in the program.

## Pin the tools {#toolchain}

`toolchain` sets the versions of the tools for native builds:

```json
"toolchain": { "wabt": "1.0.41", "simde": "0.8.2" }
```

`vyrn update --locked` downloads these versions. `vyrn deps` lists each tool with its version and location, and the modules the program loads.

## Open a repository in the playground {#playground}

The [playground](/play.html) opens a public repository from GitHub, GitLab, Codeberg or Gitea. Add the address of a repository, a folder or a file to the address of the playground:

```md
[Try it](https://vyrn-lang.github.io/play.html#open=github.com/owner/repo/blob/main/src/main.vyrn)
```

The file opens with completion, types and errors, and the page has a button to the same file on its host. Edits stay in the reader's browser.

The packages in `vyrn.json` load too, if the repository holds its `vyrn.lock` and they come from one of these hosts. A package whose text does not match the hash in the lock is refused.

## C and Rust libraries {#c}

The `libraries` key describes the C libraries that a program can call, with their headers, C files and linker options. `"by": "std/foreign/c"` says that the library is C.

`"by": "std/foreign/rust"` builds a Rust crate. See [Rust crates](/guide/rust-crates.html). The other way round, `vyrn build` makes a Rust crate of a Vyrn module: see [Vyrn in a Rust program](/guide/vyrn-in-rust.html).

A module declares a function with `extern "sqlite3" fn`, and clang compares the declaration with the header.

A library's `on` key replaces these options on one system, such as `windows`.

Only the project itself can allow C or Rust code. The `libraries` key of a dependency is ignored unless the project names that library, with `from` as the dependency's directory or its place on GitHub:

```json
"libraries": {
    "sqlite3": { "from": "libs/sqlite" },
    "box3d": { "from": "github:someone/vyrn-box3d@v1.2/lib" }
}
```

Files from GitHub are fetched once and pinned in `vyrn.lock`. `vyrn update box3d` moves the pin.

## Server and browser code {#audience}

`audience` assigns directories to one side:

```json
"audience": { "server": ["server"], "client": ["client"], "universal": ["shared"] }
```

[A file imports only from its own side and from shared](../../pictures.von#audience)

An import across is a compile error. This keeps passwords and database code out of the browser program. `vyrn why file.vyrn` prints the side of a file.

## Prove every check {#proved}

`proved` lists files in which every run-time check has to be [proved](/guide/proved.html). `vyrn laws` records the promises of their functions, and a later version that promises less is an error.
