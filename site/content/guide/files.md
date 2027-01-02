---
title: "Files"
description: "Read, write and replace files, list directories, and store a value as JSON."
group: "Programs"
order: 3
---

## Read and write {#read}

[files](../../guide/files.vyrn)

1. `readFile(path)?` The text of a file. It fails if the file is missing or is not valid UTF-8.
2. `writeAtomic(path` Writes to a temporary file and renames it over the old one.
3. `appendFile(path` Adds to the end.
4. `removeFile(path)?` Deletes the file.

```console
$ vyrn run site/guide/files.vyrn
3 lines
error: cannot find `missing.txt`
```

`readFileBytes` reads any file as bytes.

The error of every call is a `FileError`. It prints as a sentence, and `match` tells its cases apart:

- `NotFound`
- `Denied`
- `OutsideFolder`
- `NotText`
- `AcrossDevices`
- `FileFault`

## Lock a program into a folder {#lock}

A path can be absolute, or relative to the folder where the program is started. The program can open every file that you can.

If a program works on files or names from strangers, lock it into one folder:

```console
$ vyrn run --dir site/guide site/guide/files.vyrn
error: `notes.tmp.txt` is outside the folder this program is locked into
error: `missing.txt` is outside the folder this program is locked into
```

This is the program from above. Its paths still start at the folder where you run it, so they lie outside `site/guide`.

- `..` and links do not lead out of the folder.
- The program cannot start other programs or call C libraries.
- The network stays open.

`vyrn serve` has the same option. `vyrn build --dir data` makes an executable that is always locked.

## Writes that are interrupted {#atomic}

A program can be stopped in the middle of a write:

| Function | The file afterwards |
| --- | --- |
| `writeFile` | cut short |
| `writeAtomic` | the old content or the new content |

After a power cut, the rename can be on disk while the content is not. For data that has to survive that, use `writeAtomic(path, text, durable: true)`. It waits for the disk.

## Directories {#directories}

| Function | Effect |
| --- | --- |
| `createDir` | creates a directory with its missing parents |
| `listDir` | returns the entries sorted by name, each with `isDir` |
| `removeDir`, `removeFile` | `Ok(true)` if something was removed, `Ok(false)` if the path did not exist |

[std/files](/docs/std/files.html) lists all functions.

## A value as a file {#values}

A record can be saved as JSON and is checked when it is read again:

[savedvalue](../../guide/savedvalue.vyrn)

1. `loadFile<Config>` Reads the file and passes the text to the function in the second argument.
2. `Corrupt(issues)` The file is not valid JSON or breaks a rule of `Config`.
3. `toJson(Config` Writes the value.
4. `writeFile(path` Stands for a file edited by hand, with a port that breaks the rule.

```console
$ vyrn run site/guide/savedvalue.vyrn
no file yet
shop on port 8080
corrupt: port validation failed for `Config.port`
```

`Unreadable(why)` means that the file is there and could not be read. `loadFileOr` returns a default for every one of these cases. A program that then saves overwrites the file.

If its content matters, use `loadFile`.
