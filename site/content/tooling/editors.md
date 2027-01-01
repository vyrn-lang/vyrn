---
title: "Editors"
description: "Install the VS Code extension, or connect another editor to the Vyrn language server."
group: "Workspace"
order: 2
---

## Install {#get}

1. [Install Vyrn](/install.html). The language server `vyrn-lsp` is part of it.
2. Download the `.vsix` file from the newest [release](/releases.html). The extension is not in the marketplace.
3. Install the file:

```sh
code --install-extension vyrn-vscode-<version>.vsix
```

## Find your way {#navigate}

| Action | Key | Result |
| --- | --- | --- |
| Hover | | the type, the signature and the documentation of a name |
| Go to definition | F12 | its declaration, also in another file |
| Find all references | Shift+F12 | each place in the project that uses it |
| Outline | Ctrl+Shift+O | the functions, types and tests of the file |

[A search follows the declaration, and skips other things with the same name](../../pictures.von#references)

The cursor on a name marks its uses in the file, with reads and writes in different colours.

## Change code {#edit}

- **Errors** appear as you type. They are the errors of `vyrn check`, also for imported files.
- **Completion** lists names in scope and the members of a value after the dot.
- **Rename** (F2) changes a name in all files. If one use cannot be changed, nothing is.
- **Format** (Shift+Alt+F) works like `vyrn fmt`, with the rules of the project, and on each save if you turn that on in VS Code.
- **Inlay hints** show types that are not written, and the places where a value is moved.
- **Glyphs** after an expression show what it costs: `⧉` a copy, `⊞` an allocation, `↗` an array that may grow,
  `?` a check that stays, `⇒` a check that is proved. Point at a glyph to read why. The link in its
  box shows the full proof.

In a `.vyx` file, completion also has components, their props and the classes of the theme.

## Run from the file {#run}

The editor shows commands above the code they apply to:

| Above | Commands |
| --- | --- |
| `fn main` | Run, [Debug](/tooling/debugging.html) |
| a `test` or `bench` block | run this one, or all |
| the main file of an [RPC](/web/api.html#rpc) server | Run dev server |
| a function of an [API](/web/api.html) | shows its method and path |

## Settings {#settings}

Both settings are optional. Without them, the extension looks in `PATH`.

| Setting | Value |
| --- | --- |
| `vyrn.serverPath` | the location of `vyrn-lsp` |
| `vyrn.path` | the location of `vyrn`, for the commands above the code |

## Other editors {#other}

An editor with a client for the Language Server Protocol can start `vyrn-lsp`. The server uses standard input and output, and needs no arguments. The commands above the code are part of the VS Code extension.

For colours without a server, use the [TextMate grammar](https://github.com/vyrn-lang/vyrn/blob/main/editor/vscode/vyrn.tmLanguage.json).
