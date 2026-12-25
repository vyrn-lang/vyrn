# std/storage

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

## LoadResult

```vyrn
type LoadResult<T> = Missing | Corrupt | Loaded<T>
```

What `loadFile` found. A missing file is not a corrupt one.

## loadFile

```vyrn
fn loadFile<T>(path: String, decode: fn(String) -> Validation<T>) -> LoadResult<T>
```

Reads the file at `path` and decodes its text. A file that cannot be read
is `Missing`; `Corrupt` holds every issue `decode` reports.

## loadFileOr

```vyrn
fn loadFileOr<T>(path: String, decode: fn(String) -> Validation<T>, other: consume T) -> T
```

The value `loadFile` finds, or `other` where the file is missing or corrupt.

## writeAtomic

```vyrn
fn writeAtomic(path: String, content: String) -> Result<Bool, String>
```

Writes `content` to `path` atomically, through a temp in the same directory.
A failed write leaves `path` untouched. A host effect, so generators and
comptime code cannot call it.

The temp is `<path>.tmp.<seed>` with a per-call seed, so concurrent writers
never share a temp; the last rename wins. A failure removes the temp; a
crash can leave one behind.
