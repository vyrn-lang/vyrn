# std/files

Files and directories: read, write, append to, copy, rename and remove a
file, and create, list and remove a directory.

```vyrn
import { NotFound, readFile } from "std/files"

/// The settings, or `{}` if there is no file yet.
fn settings() -> Result<String, String> {
    let text = readFile("settings.json")
    if let Err(NotFound(_)) = text {
        return Ok("{}")
    }
    return match text {
        Ok(t) => Ok(t),
        Err(why) => Err("\{why}"),
    }
}
```

`std/runtime` serves every call over WASI. A generator may only read and
list, through the loader's resolver and limited to the paths its caller
passed, and each read is recorded as a cache input. Every result, the error
half included, is the caller's.

## NotFound

```vyrn
type NotFound = { path: String }
```

Nothing is at `path`.

## Denied

```vyrn
type Denied = { path: String }
```

The program may not do this at `path`.

## OutsideFolder

```vyrn
type OutsideFolder = { path: String }
```

`path` leaves the folder that the program is locked into with `--dir`.

## NotText

```vyrn
type NotText = { path: String }
```

The file at `path` is not UTF-8. `readFileBytes` reads it.

## AcrossDevices

```vyrn
type AcrossDevices = { path: String }
```

`path` is on another device than the file to rename.

## FileFault

```vyrn
type FileFault = { path: String, act: String }
```

Anything else: the disk is full, a file to read has 1 GiB or more, a directory is
where a file has to be, or a directory to remove is not empty. `act` is what failed,
such as `read`.

## FileError

```vyrn
type FileError = NotFound | Denied | OutsideFolder | NotText | AcrossDevices | FileFault
```

Why a file or a directory could not be used. It prints as a sentence that
names the path.

## readFile

```vyrn
fn readFile(p: String) -> Result<String, FileError>
```

The text of the file at `p`. A path that holds a NUL names no file.

## readFileBytes

```vyrn
fn readFileBytes(p: String) -> Result<Array<UInt8>, FileError>
```

The bytes of the file at `p`.

## writeFile

```vyrn
fn writeFile<B: Bytes>(p: String, b: B) -> Result<Bool, FileError>
```

Creates or truncates the file at `p` and writes `b`, text or bytes.
`Ok(true)` when every byte was written.

## appendFile

```vyrn
fn appendFile<B: Bytes>(p: String, b: B) -> Result<Bool, FileError>
```

Writes `b`, text or bytes, at the end of the file at `p`, which is created if
it is missing.

## copyFile

```vyrn
fn copyFile(from: String, to: String) -> Result<Bool, FileError>
```

Creates or truncates the file `to` and writes the bytes of `from` to it. A file that
this creates may be read, written and run by whom `from` may, less what the system
takes from every new file. The whole file is held in memory between the two.

## renameFile

```vyrn
fn renameFile(from: String, to: String) -> Result<Bool, FileError>
```

Renames the file `from` to `to`, replacing `to`. An error names `to`, or `from`
if nothing is there.

## fsyncFile

```vyrn
fn fsyncFile(p: String) -> Result<Bool, FileError>
```

Flushes the file at `p` to the disk. Of a directory it flushes the names, so a file
that was created, renamed or removed there stays so after a power cut.

## removeFile

```vyrn
fn removeFile(p: String) -> Result<Bool, FileError>
```

Removes the file at `p`, or the symbolic link and not what it names.
`Ok(false)` if nothing was there; a directory is an `Err`.

## removeDir

```vyrn
fn removeDir(p: String) -> Result<Bool, FileError>
```

Removes the empty directory at `p`; `Ok(false)` if nothing was there.

## createDir

```vyrn
fn createDir(p: String) -> Result<Bool, FileError>
```

Creates the directory `p` and every missing one above it; `Ok(false)` if
it was there already.

## FileInfo

```vyrn
type FileInfo = { isDir: Bool, size: Int64, modifiedMs: Int64 }
```

What a path names: a directory or a file, its size in bytes, and when it was
last written, in milliseconds since 1970 (`std/time`'s `fromMillis` takes
them). A symbolic link is read as what it names.

## fileInfo

```vyrn
fn fileInfo(p: String) -> Result<FileInfo, FileError>
```

What is at `p`.

## exists

```vyrn
fn exists(p: String) -> Bool
```

Whether `p` names a file or a directory. The answer may be stale by the time
it is used: to read a file that may be missing, match on `readFile`.

## DirEntry

```vyrn
type DirEntry = { name: String, isDir: Bool }
```

An entry of a directory: its name, without the path, and whether it is a
directory itself.

## listDir

```vyrn
fn listDir(p: String) -> Result<Array<DirEntry>, FileError>
```

What is directly under the directory `p`, by name, without `.` and `..`. A name
that is not UTF-8 holds U+FFFD in place of each wrong byte, and then names no file.
