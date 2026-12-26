---
title: "Files"
description: "Read a file, write one so that a crash leaves no torn copy, and list a directory. Every call returns a `Result`, so no failure is silent."
group: "Programs"
order: 3
---

## Read and write {#read}

`readFile` returns the whole text, or a message that says why it cannot. A file that is not UTF-8 is an error there. `readFileBytes` reads any file.

`writeFile` replaces the text of a file, and `appendFile` adds to its end. `writeFile` empties the file before it writes, so a crash in the middle leaves a part of the text. `writeAtomic` writes a new file beside the old one and renames it over, so a reader sees all of one or all of the other.

[files](../../guide/files.vyrn)

```console
$ vyrn run site/guide/files.vyrn
3 lines
error: cannot read `missing.txt`
```

`writeAtomic` survives a crash of the program. To survive a power cut, the new file must also reach the disk before the rename. [std/storage](/docs/std/storage.html) says how to do that with `fsyncFile`.

## Directories {#directories}

`createDir` makes a directory and every missing one above it. `listDir` returns the names in one, sorted. `listDirKinds` does the same and ends each directory's name with `/`.

`removeFile` and `removeDir` answer `Ok(false)` where nothing was there, so a second call is no error. [std/fs](/docs/std/fs.html) lists every function.

## A value as a file {#values}

`toJson` turns a value into text. `loadFile` reads the file and gives the text to your decoder, which checks it against the type.

[savedvalue](../../guide/savedvalue.vyrn)

```console
$ vyrn run site/guide/savedvalue.vyrn
no file yet
shop on port 8080
corrupt: port validation failed for `Config.port`
```

`loadFileOr` takes a value to use where nothing was loaded. It says nothing about why, so use `loadFile` where a corrupt file matters.
