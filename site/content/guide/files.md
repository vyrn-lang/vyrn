---
title: "Files"
description: "Read, write and replace files, list directories, and store a value as JSON."
group: "Programs"
order: 3
---

## Read and write {#read}

[files](../../guide/files.vyrn)

```console
$ vyrn run site/guide/files.vyrn
3 lines
error: cannot read `missing.txt`
```

`readFile` returns the text of a file. It fails if the file is missing or is not valid UTF-8. `readFileBytes` reads any file as bytes.

`writeFile` overwrites a file in place. If the program is stopped in the middle, the file is cut short. `writeAtomic`, used here, writes to a temporary file and renames it over the old one, and the file has either the old content or the new content at every moment.

After a power cut, the rename can be on disk while the content is not. For data that has to survive that, call `fsyncFile` as described in [std/storage](/docs/std/storage.html).

## Directories {#directories}

`createDir` creates a directory with its missing parents. `listDir` returns the names in a directory in sorted order, and `listDirKinds` adds a `/` to the names of directories.

`removeFile` and `removeDir` return `Ok(true)` if something was removed and `Ok(false)` if the path did not exist. [std/fs](/docs/std/fs.html) lists all functions.

## A value as a file {#values}

[savedvalue](../../guide/savedvalue.vyrn)

```console
$ vyrn run site/guide/savedvalue.vyrn
no file yet
shop on port 8080
corrupt: port validation failed for `Config.port`
```

The value is written as JSON. `loadFile` reads the file and passes the text to the function in its second argument, here `fromJson<Config>`, which checks the rules of `Config`. The third line of the output is the result for a file that was edited by hand to port 0.

`loadFileOr` returns a default for a missing and for a corrupt file. A program that then saves overwrites the corrupt file. If its content matters, handle `Corrupt` separately with `loadFile`.
