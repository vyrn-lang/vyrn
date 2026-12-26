---
title: "Projects and dependencies"
description: "Start a project, add a package, pin what a build may fetch, and build with no network."
group: "Workspace"
order: 1
---

## Start one {#manifest}

A single file needs no project. For more, `vyrn new shop` makes a directory with three files: `src/main.vyrn`, a `.gitignore` and this `vyrn.json`:

```json
{
    "name": "shop",
    "main": "src/main.vyrn",
    "dependencies": {}
}
```

`main` is the file that `vyrn run`, `check` and `build` use when you name none.

## C libraries {#c}

The manifest's `c` key names each C library a program may call: its headers, your own C files and what to link. A module then declares a function as `extern "sqlite3" fn`, and clang checks the declaration against the header. Only the root project's key counts, so a dependency cannot start to call C on its own.

## Add a dependency {#deps}

There is no package server. A dependency is an address on GitHub or any `https:` address:

```sh
vyrn add github:owner/repo@v1.2.0/src/parse.vyrn
```

This fetches the file, adds it to `vyrn.json` under a short name and records its hash in `vyrn.lock`. Import it by that name: `import { parse } from "parse"`. `--name` chooses another.

Commit `vyrn.lock`. Every later build compares the file with its hash and stops if it differs. [Explore](/explore.html) lists packages.

## Update {#update}

Only `vyrn update` changes a pin. `vyrn update parse` does it for one dependency.

## Build with no network {#vendor}

`vyrn vendor` copies every dependency into `vyrn_vendor/`. Commit it, and the project builds even if the original is deleted. `--offline` refuses the network, which is useful in CI.

## Pin the tools {#toolchain}

The `toolchain` key sets the versions of the tools the compiler uses, such as `wabt` for native builds:

```json
"toolchain": { "wabt": "1.0.41", "simde": "0.8.2" }
```

`vyrn update --locked` downloads exactly those. `vyrn deps` lists each tool, its version and where it was found. It also shows which modules a program loads.

## Server and browser code {#audience}

`audience` says which directories belong to which side:

```json
"audience": { "server": ["server"], "client": ["client"], "universal": ["shared"] }
```

A browser file that imports a server file is then an error, so a secret or a database call cannot reach the page. `vyrn why file.vyrn` says which side a file is on.

## Prove every check {#proved}

`proved` lists files in which every run-time check must be [proved away](/guide/proved.html). `vyrn laws` records what their functions promise, and a later version that promises less is refused.
