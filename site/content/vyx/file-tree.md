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

The tree is one stop of the Tab key. The up and down arrows move between rows, the right arrow opens a folder, and the left arrow closes it. A letter typed on a row starts the filter, and Escape clears it. [vyrn-ui.js](/vyx/using.html#assets) handles these keys. Without it, folders still open, and every row is a stop.

## Icons {#icons}

`std/codekit/files.json` lists 183 icons, and the file names, endings and folder names of each. The icons take their colours from the palette. `<FileIcon>` shows one icon without a tree:

```html
<FileIcon path="src/main.rs"/>
```

## Props {#props}

`<FileTree>` takes its rows as `nodes`. All other props are optional.

[FileTree](../../../std/codekit/FileTree.vyx)

`<FileRows>` writes the rows of one folder, and `<FileTree>` calls it.

[FileRows](../../../std/codekit/FileRows.vyx)

[FileIcon](../../../std/codekit/FileIcon.vyx)
