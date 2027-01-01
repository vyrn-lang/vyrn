# std/types/float64

The home of `Float64`: its builtin methods, which the machine supplies.

## Float64.parse

```vyrn
fn Float64.parse(s: String) -> Option<Float64>
```

`s` as a decimal number, correctly rounded: `1.5`, `-2`, `1e3`. It also
reads `+1`, `.5` and `5.`.
`None` for any other text. A number too large is `inf` and one too small a zero.

## Float64.sqrt

```vyrn
fn Float64.sqrt(self: Float64) -> Float64
```

The square root, rounded to the nearest value. It is NaN below zero.
