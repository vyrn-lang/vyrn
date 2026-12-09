# std/float64

The home of `Float64`: its builtin methods, which the machine supplies.

## Float64.sqrt

```vyrn
fn Float64.sqrt(self: Float64) -> Float64
```

The correctly rounded square root; NaN below zero, and -0.0 at -0.0.
