---
title: "Walk a directory"
description: "List all files below a directory, each with its size in bytes."
group: "Files and network"
order: 1
---

## Every file below {#walk}

[howwalk](../../guide/howwalk.vyrn)

1. `listDirKinds(dir)?` The names in one directory. If it cannot be read, the walk ends with an error that contains the path.
2. `name.endsWith("/")` The names of directories end in `/`.
3. `total += walk(` The function calls itself for a directory.
4. `createDir("walk.tmp/notes")` The example makes its own files, and removes them at the end.

```console
$ vyrn run site/guide/howwalk.vyrn
walk.tmp/a.txt 5
walk.tmp/notes/b.txt 12
17 bytes
```

To skip a directory that cannot be read, handle the `Result` with `match` in the loop.
