# std/float32

The home of `Float32`: its builtin methods, which the machine supplies.

## Float32.parse

```vyrn
fn Float32.parse(s: String) -> Option<Float32>
```

`s` as a decimal number, as `Float64.parse` reads it, rounded once to the
nearest `Float32`.

## Float32.sqrt

```vyrn
fn Float32.sqrt(self: Float32) -> Float32
```

The correctly rounded square root; NaN below zero, and -0.0 at -0.0.
