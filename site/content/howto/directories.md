---
title: "Walk a directory"
description: "List every file under a directory with its size, and add the sizes up."
group: "Files and network"
order: 1
---

## Every file below {#walk}

`listDirKinds` ends the name of a directory with `/`. If a name ends that way, the function calls itself for it.

[howwalk](../../guide/howwalk.vyrn)

```console
$ vyrn run site/guide/howwalk.vyrn
walk.tmp/a.txt 5
walk.tmp/notes/b.txt 12
17 bytes
```

`?` stops at the first directory or file that cannot be read, and the message names it. To skip it and continue, use `match` there.
