# std/project

The project file `vyrn.von`, as a type: every key, its default and its rules.

The file holds one `Project`. It lies in the folder of the project, and `vyrn` finds it from
any file below. A key that is left out has the default that stands here, and a single program
needs no project file:

```vyrn
import { Project } from "std/project"

fn project() -> Project {
    return Project { main: "app/main.vyrn", proved: ["core/**"] }
}
```

A path starts at the folder of the file. A glob does too: `*` and `?` match within one name,
and `**` matches any number of folders.

## Project

```vyrn
type Project = { main: String = "", server: String = "", client: String = "", public: String = "", dependencies: Map<String, String> = [:], libraries: Map<String, any Library> = [:], settings: Map<String, String> = [:], build: Build = Build {}, artifacts: Map<String, any Product> = [:], audience: Audience = Audience {}, roles: Map<String, Role> = [:], proved: Array<String> = [], languages: Array<Language> = [], hints: Map<String, Strictness> = [:], stylesheets: Array<String> = [], inputs: Array<String> = [], format: Format = Format {}, toolchain: Map<Tool, String> = [:] }
```

What a project says of itself.

### `main: String = ""`

The program that a command takes if it names none, such as `vyrn run`.

### `server: String = ""`

The module whose `handle` answers the requests of `vyrn dev`.

### `client: String = ""`

The module that `vyrn dev` builds for the browser.

### `public: String = ""`

The folder of files that `vyrn dev` serves as they are.

### `dependencies: Map<String, String> = [:]`

What an import may name by a short name: `"icons"` for `"github:owner/repo@v1/icons.json"`.

### `libraries: Map<String, any Library> = [:]`

The libraries of other languages that an `extern "name"` declaration may name.

### `settings: Map<String, String> = [:]`

Values of build settings for every command, each as the source writes it:
`"std/log.lowest": "Debug"`.

### `build: Build = Build {}`

What only `vyrn build` reads.

### `artifacts: Map<String, any Product> = [:]`

What `vyrn build` makes, by name: an `Artifact` for a program and the place it runs, or a
record of another module, such as `RustCrate` of `std/foreign/rust`.

### `audience: Audience = Audience {}`

The folders whose modules only the server or only the page may import.

### `roles: Map<String, Role> = [:]`

Folders whose modules must answer a contract, such as `"routes"`.

### `proved: Array<String> = []`

Globs of the modules where every check must be proved.

### `languages: Array<Language> = []`

Which module reads which files. The last entry that names a file decides.

### `hints: Map<String, Strictness> = [:]`

How strict a rule of a hint library is: `"a11y/img-alt": "error"`.

### `stylesheets: Array<String> = []`

Globs of CSS files that no layout links and whose classes the editor offers.

### `inputs: Array<String> = []`

Globs of other files that a generator reads and the editor watches.

### `format: Format = Format {}`

The rules of `vyrn fmt`.

### `toolchain: Map<Tool, String> = [:]`

The exact version of each tool that a command may fetch.

## Build

```vyrn
type Build = { settings: Map<String, String> = [:], processor: "v1" | "v2" | "v3" | "v4" | "native" = "v2" }
```

What only `vyrn build` reads.

### `settings: Map<String, String> = [:]`

Values of build settings, over those of `Project.settings`.

### `processor: "v1" | "v2" | "v3" | "v4" | "native" = "v2"`

The x86-64 processor a native program is built for, by its level, or `"native"` for this machine.

## Product

```vyrn
protocol Product
```

What a project builds from one of its modules, `entry`. An `Artifact` is a program. A record of
another module with an `impl` of this is a package of another language, which that module
writes: a `RustCrate` of `std/foreign/rust`, or a record of the project's own.

## Artifact

```vyrn
type Artifact = { entry: String, target: "native" | "wasi" | "browser" }
```

One program of a project.

### `target: "native" | "wasi" | "browser"`

The machine itself, WebAssembly with files, or a web page.

## Audience

```vyrn
type Audience = { server: Array<String> = [], client: Array<String> = [], universal: Array<String> = [] }
```

The names of folders whose modules one side alone may import.

## Role

```vyrn
type Role = { module: String, contract: String, except: Option<Array<String>> = None }
```

The contract of a folder.

### `module: String`

The module that declares the contract, such as `"std/web/pages"`.

### `except: Option<Array<String>> = None`

Files of the folder that do not answer it, by name without the ending. If this is `None`,
the module of the contract says which.

## Language

```vyrn
type Language = { files: String where value.byteLength > 0, module: String, icon: String = "" }
```

The module that reads some files of the project.

### `module: String`

The module. An empty text leaves the files to no module.

### `icon: String = ""`

The picture of these files in the playground, an svg.

## Strictness

```vyrn
type Strictness = "off" | "warning" | "error"
```

How a hint library reports a rule.

## Tool

```vyrn
type Tool = "wasmtime" | "cargo-nextest" | "wabt" | "simde" | "binaryen" | "lean"
```

A tool that `toolchain` can pin.

## Host

```vyrn
type Host = "linux" | "macos" | "windows"
```

A system a library is built on.

## Library

```vyrn
protocol Library
```

A library of another language. A record with an `impl` of it says how the library is built,
and its module builds it: `CLibrary` of `std/foreign/c`, `RustLibrary` of `std/foreign/rust`,
or a record of the project's own.

## Package

```vyrn
type Package = { from: String where value.byteLength > 0, changes: Option<any Library> = None }
```

A library that another project file describes: the one of a folder with its own `vyrn.von`, or
of a folder in a repository.

### `from: String where value.byteLength > 0`

The folder, as `libs/sqlite` or `github:owner/repo@v1/folder`.

### `changes: Option<any Library> = None`

What this project says otherwise. An array that is given there replaces the one of the
description.

## Format

```vyrn
type Format = { lineWidth: Int64 where value >= 1 && value <= 65535 = 100, indent: Int64 where value >= 0 && value <= 65535 = 4, tabs: Bool = false, lineBreaks: "keep" | "fit" = "keep", trailingComma: Bool = true, shortBodies: Bool = true, braceOnOwnLine: Bool = false, blankLines: Bool = true, mostPerLine: Map<ListKind, Int64> = [:], skip: Array<String> = [] }
```

The layout that `vyrn fmt` writes.

### `lineWidth: Int64 where value >= 1 && value <= 65535 = 100`

The column a line breaks at.

### `indent: Int64 where value >= 0 && value <= 65535 = 4`

The spaces of a level.

### `tabs: Bool = false`

Whether a tab stands for a level.

### `lineBreaks: "keep" | "fit" = "keep"`

`"keep"` leaves the line breaks of the source, and `"fit"` joins what fits on a line.

### `trailingComma: Bool = true`

Whether the last item of a list on several lines has a comma.

### `shortBodies: Bool = true`

Whether a body of one statement may share the line of its braces.

### `braceOnOwnLine: Bool = false`

Whether the opening brace after a header of several lines has a line of its own.

### `blankLines: Bool = true`

Whether a blank line stands around a declaration of several lines.

### `mostPerLine: Map<ListKind, Int64> = [:]`

The most items on one line of a list.

### `skip: Array<String> = []`

Globs of files to leave alone.

## ListKind

```vyrn
type ListKind = "parameters" | "arguments" | "fields" | "elements" | "names" | "patterns"
```

A list of the language's grammar.
