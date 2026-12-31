# std/float64

The home of `Float64`: its builtin methods, which the machine supplies.

## Float64.parse

```vyrn
fn Float64.parse(s: String) -> Option<Float64>
```

`s` as a decimal number, correctly rounded: `1.5`, `-2`, `1e3`. `None`
for any other text. A number too large is `inf` and one too small a zero.

## Float64.sqrt

```vyrn
fn Float64.sqrt(self: Float64) -> Float64
```

The correctly rounded square root; NaN below zero, and -0.0 at -0.0.
