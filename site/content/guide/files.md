---
title: "Files"
description: "Read and write files, replace one safely, and list a directory. Every call returns a `Result`."
group: "Programs"
order: 3
---

## Read and write {#read}

`readFile` returns the whole text, or an error message if the file cannot be read or is not UTF-8. `readFileBytes` returns the bytes of any file.

`writeFile` replaces the text of a file, and `appendFile` adds to its end. If the program crashes during `writeFile`, only a part of the text is in the file. `writeAtomic` writes a new file and then renames it to the old name. After a crash the file has either the old text or the new one.

[files](../../guide/files.vyrn)

```console
$ vyrn run site/guide/files.vyrn
3 lines
error: cannot read `missing.txt`
```

`writeAtomic` survives a crash of the program. To survive a power cut, the new file must also reach the disk before the rename. [std/storage](/docs/std/storage.html) says how to do that with `fsyncFile`.

## Directories {#directories}

`createDir` makes a directory and every missing one above it. `listDir` returns the names in one, sorted. `listDirKinds` does the same and ends each directory's name with `/`.

If there is nothing to remove, `removeFile` and `removeDir` return `Ok(false)` and not an error. [std/fs](/docs/std/fs.html) lists every function.

## A value as a file {#values}

`toJson` turns a value into text. `loadFile` reads the file and gives the text to your decoder, which checks it against the type.

[savedvalue](../../guide/savedvalue.vyrn)

```console
$ vyrn run site/guide/savedvalue.vyrn
no file yet
shop on port 8080
corrupt: port validation failed for `Config.port`
```

`loadFileOr` returns a value of your choice if the file is missing or corrupt. Use `loadFile` if the program has to tell these two apart.
