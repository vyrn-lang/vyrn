# std/files/safe-writes

## Missing

```vyrn
type Missing = {  }
```

## Corrupt

```vyrn
type Corrupt = { value: Array<Issue> }
```

## Loaded

```vyrn
type Loaded<T> = { value: T }
```

## Unreadable

```vyrn
type Unreadable = { why: FileError }
```

A file is there, or may be, and cannot be read. A save would replace it.

## LoadResult

```vyrn
type LoadResult<T> = Missing | Unreadable | Corrupt | Loaded<T>
```

What `loadFile` found.

## loadFile

```vyrn
fn loadFile<T>(path: String, decode: fn(String) -> Validation<T>) -> LoadResult<T>
```

Reads the file at `path` and decodes its text. `Corrupt` holds every issue
`decode` reports.

## loadFileOr

```vyrn
fn loadFileOr<T>(path: String, decode: fn(String) -> Validation<T>, other: consume T) -> T
```

The value `loadFile` finds, and otherwise `other`: a file that cannot be read
and a corrupt one give `other` too, so a program that saves over the file
matches on `loadFile` instead.

## writeAtomic

```vyrn
fn writeAtomic(path: String, content: String, durable: Bool = false) -> Result<Bool, FileError>
```

Writes `content` to `path` atomically, through a temp in the same directory.
A failed write leaves `path` untouched. A host effect, so generators and
comptime code cannot call it.

The temp is `.tmp.<seed>` with a per-call seed, so concurrent writers never
share a temp; the last rename wins. A failure removes the temp; a crash can
leave one behind. Only the owner can read the temp. The file keeps the
permissions it had, and a new one gets the usual ones.

With `durable`, an `Ok` means that `content` is on the disk, and a power cut at any
time leaves the whole old file or the whole new one.
