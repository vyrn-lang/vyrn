# std/uuid

UUIDs (RFC 9562): random ids, ids that sort by the time they were made, and
the ones a program is sent.

```vyrn
import { print } from "std/io"
import { Uuid } from "std/uuid"

fn main() -> Int64 {
    print(Uuid.ordered())
    return match Uuid.parse("not an id") {
        Some(_) => 1,
        None => 0,
    }
}
```

## Uuid

```vyrn
type Uuid = String where isUuid(..)
```

A UUID as text: 32 lower-case hex digits in groups of 8, 4, 4, 4 and 12. Two ids are
equal if their texts are equal, and a `Uuid` works as a `String`.

## Uuid.random

```vyrn
fn Uuid.random() -> Uuid
```

A version 4 id: 122 random bits.

## Uuid.ordered

```vyrn
fn Uuid.ordered() -> Uuid
```

A version 7 id: the time to 1/4096 of a millisecond, then 62 random bits. Ids
sort as text by that time, so a database index grows at its end. Two ids are in no
order if the clock showed the same time for both, as a web page's does for a whole
millisecond, and in the wrong one if it was set back between them. An id shows when
it was made, so use `random` if that is a secret.

## Uuid.parse

```vyrn
fn Uuid.parse(text: String) -> Option<Uuid>
```

The id `text` writes, in either case; `None` if `text` is not an id.
