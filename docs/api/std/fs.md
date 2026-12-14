# std/fs

Files and directories: read and write a file whole, rename it, flush it,
and list a directory.

Every function is an `intrinsic fn` that `std/runtime` serves over WASI;
a generator reads through the loader's resolver instead, limited to the
paths its caller passed, and records each read as a cache input. Every
result, the error half included, is the caller's.

## readFile

```vyrn
fn readFile(p: String) -> Result<String, String>
```

The text of the file at `p`, or why it cannot be read: it is missing or is
not UTF-8. A path that holds a NUL names no file.

## readFileBytes

```vyrn
fn readFileBytes(p: String) -> Result<Array<UInt8>, String>
```

The bytes of the file at `p`, or why it cannot be read.

## writeFile

```vyrn
fn writeFile(p: String, s: String) -> Result<Bool, String>
```

Creates or truncates the file at `p` and writes `s`; `Ok(true)` when every
byte was written.

## writeFileBytes

```vyrn
fn writeFileBytes(p: String, b: Array<UInt8>) -> Result<Bool, String>
```

Creates or truncates the file at `p` and writes `b`.

## renameFile

```vyrn
fn renameFile(from: String, to: String) -> Result<Bool, String>
```

Renames the file `from` to `to`, replacing `to`.

## fsyncFile

```vyrn
fn fsyncFile(p: String) -> Result<Bool, String>
```

Flushes the file at `p` to the disk.

## listDir

```vyrn
fn listDir(p: String) -> Result<Array<String>, String>
```

The entry names directly under the directory `p`, sorted, without `.` and
`..`.

## listDirKinds

```vyrn
fn listDirKinds(p: String) -> Result<Array<String>, String>
```

`listDir` with a trailing `/` on each directory's name.
