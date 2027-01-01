# std/types/float32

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

The square root, rounded to the nearest value. It is NaN below zero.
