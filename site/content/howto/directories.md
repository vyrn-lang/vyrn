---
title: "Walk a directory"
description: "List all files below a directory, each with its size in bytes."
group: "Files and network"
order: 1
---

## Every file below {#walk}

[howwalk](../../guide/howwalk.vyrn)

```console
$ vyrn run site/guide/howwalk.vyrn
walk.tmp/a.txt 5
walk.tmp/notes/b.txt 12
17 bytes
```

`listDirKinds` returns the names in one directory and adds a `/` to those of directories. `walk` calls itself for these. `main` creates a small directory first and removes it at the end.

If a directory cannot be read, `?` ends the walk with an error that contains its path. To skip such a directory, handle the `Result` with `match` in the loop.
