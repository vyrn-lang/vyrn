---
title: "File tree"
description: "Files in folders that open and close, with an icon per kind of file, a filter and the arrow keys."
group: "Code and files"
order: 4
---

## Example {#example}

`fileTree` turns a list of paths into rows. A folder that holds only one folder shares its row.

[ProjectFiles](../../demos/ProjectFiles.vyx)

## Links or buttons {#rows}

With `to`, each file is a link that starts with that text. Without it, each file is a button with its path in `data-path`, and your script handles the click.

## Keyboard {#keyboard}

The Tab key moves to the tree and then past it. Inside:

| Key | Effect |
| --- | --- |
| up, down | move between rows |
| right, left | open and close a folder |
| a letter | starts the filter |
| Escape | clears the filter |

[vyrn-ui.js](/vyx/using.html#assets) handles these keys. Without it, folders still open, and Tab stops at every row.

## Icons {#icons}

`std/codekit/files.json` lists 183 icons, and the file names, endings and folder names of each. The icons take their colours from the palette. `<FileIcon>` shows one icon without a tree:

```vyx
<FileIcon path="src/main.rs"/>
```

If a file has an icon of its own, pass the text of its svg in `icons`, by the path of the file. `<FileTree>`, `<Diff>` and `<Patch>` take the same map:

```vyx
<FileTree :nodes='fileTree(["orders.calc"])' :icons='["orders.calc": svg]'/>
```

The svg keeps its colours. If it uses `currentColor`, it takes the colour of the text. It is drawn as an image, so scripts in it do not run.

## Props {#props}

`<FileTree>` takes its rows as `nodes`. All other props are optional.

[FileTree](../../../std/codekit/FileTree.vyx)

`<FileRows>` writes the rows of one folder, and `<FileTree>` calls it.

[FileRows](../../../std/codekit/FileRows.vyx)

[FileIcon](../../../std/codekit/FileIcon.vyx)
