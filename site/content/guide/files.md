---
title: "Files"
description: "Read a file, write one so that a crash leaves no torn copy, and list a directory. Every call returns a `Result`, so no failure is silent."
group: "Programs"
order: 5
---

## Read and write {#read}

`readFile` returns the whole text, or a message that says why it cannot. A file that is not UTF-8 is an error there. `readFileBytes` reads any file.

`writeFile` empties the file before it writes, so a crash in the middle leaves a part of the text. `writeAtomic` writes a new file beside the old one and renames it over, so a reader sees all of one or all of the other.

[files](../../guide/files.vyrn)

```
$ vyrn run site/guide/files.vyrn
3 lines
error: cannot read `missing.txt`
```

`writeAtomic` survives a crash of the program. To survive a power cut, the new file must also reach the disk before the rename. [std/storage](/docs/std/storage.html) says how to do that with `fsyncFile`.

## Directories {#directories}

`listDir` returns the names in a directory, sorted. `listDirKinds` does the same and ends each directory's name with `/`. [std/fs](/docs/std/fs.html) lists every function.

## A value as a file {#values}

Save a value as JSON: `writeAtomic(path, toJson(config))`. `loadFile` reads it back through the decoder you give it, `s -> fromJson<Config>(s)`.

The decoder checks the text against the type. The result says apart a missing file, a corrupt one with every problem in it, and a loaded value. `loadFileOr` takes a value to use where nothing was loaded.
