# std/int64

The `impl Int64` block: `Int64.parse(s)` calls its functions with no
import.

## Int64.parse

```vyrn
fn Int64.parse(s: String) -> Option<Int64>
```

`s` as a decimal `Int64`: an optional `-`, then digits, all consumed;
anything else is `None`. `acc * 10 + d` wraps, so `"9223372036854775808"`
is `Int64.min` (`examples/numbytes.vyrn`). It reads no `+`.
