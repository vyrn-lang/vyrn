# std/fs

Files and directories: read, write, append to, copy, rename and remove a
file, and create, list and remove a directory.

`std/runtime` serves every call over WASI. A generator may only read and
list, through the loader's resolver and limited to the paths its caller
passed, and each read is recorded as a cache input. Every result, the error
half included, is the caller's.

## readFile

```vyrn
fn readFile(p: String) -> Result<String, String> effects fsRead
```

The text of the file at `p`, or why it cannot be read: it is missing or is
not UTF-8. A path that holds a NUL names no file.

## readFileBytes

```vyrn
fn readFileBytes(p: String) -> Result<Array<UInt8>, String> effects fsRead
```

The bytes of the file at `p`, or why it cannot be read.

## writeFile

```vyrn
fn writeFile(p: String, s: String) -> Result<Bool, String> effects fsWrite
```

Creates or truncates the file at `p` and writes `s`; `Ok(true)` when every
byte was written.

## writeFileBytes

```vyrn
fn writeFileBytes(p: String, b: Array<UInt8>) -> Result<Bool, String> effects fsWrite
```

Creates or truncates the file at `p` and writes `b`.

## appendFile

```vyrn
fn appendFile(p: String, s: String) -> Result<Bool, String> effects fsWrite
```

Writes `s` at the end of the file at `p`, which is created if it is missing.

## appendFileBytes

```vyrn
fn appendFileBytes(p: String, b: Array<UInt8>) -> Result<Bool, String> effects fsWrite
```

Writes `b` at the end of the file at `p`, which is created if it is missing.

## copyFile

```vyrn
fn copyFile(from: String, to: String) -> Result<Bool, String>
```

Creates or truncates the file `to` and writes the bytes of `from` to it.
The whole file is held in memory between the two.

## renameFile

```vyrn
fn renameFile(from: String, to: String) -> Result<Bool, String> effects fsWrite
```

Renames the file `from` to `to`, replacing `to`.

## fsyncFile

```vyrn
fn fsyncFile(p: String) -> Result<Bool, String> effects fsWrite
```

Flushes the file at `p` to the disk.

## removeFile

```vyrn
fn removeFile(p: String) -> Result<Bool, String> effects fsWrite
```

Removes the file at `p`, or the symbolic link and not what it names.
`Ok(false)` if nothing was there; a directory is an `Err`.

## removeDir

```vyrn
fn removeDir(p: String) -> Result<Bool, String> effects fsWrite
```

Removes the empty directory at `p`; `Ok(false)` if nothing was there.

## createDir

```vyrn
fn createDir(p: String) -> Result<Bool, String>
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
fn fileInfo(p: String) -> Result<FileInfo, String>
```

What is at `p`, or why it cannot be read: nothing is there, or the path may
not be reached.

## exists

```vyrn
fn exists(p: String) -> Bool
```

Whether `p` names a file or a directory. The answer may be stale by the time
it is used: to read a file that may be missing, match on `readFile`.

## listDir

```vyrn
fn listDir(p: String) -> Result<Array<String>, String> effects fsList
```

The entry names directly under the directory `p`, sorted, without `.` and
`..`.

## listDirKinds

```vyrn
fn listDirKinds(p: String) -> Result<Array<String>, String> effects fsList
```

`listDir` with a trailing `/` on each directory's name.
