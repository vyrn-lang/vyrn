# std/simd

The home of the SIMD vector types and the comparison masks: their builtin
methods, which the machine supplies. The rest of the vector surface is on
the type name (`F32x4.splat(x)`), because `min`, `max` and `abs` are
`std/math` exports. A lane index `k` is a compile-time constant inside the
width, which the checker refuses otherwise.

## F32x4.lane

```vyrn
fn F32x4.lane(self: F32x4, k: Int64) -> Float32
```

Lane `k`.

## F32x4.replaceLane

```vyrn
fn F32x4.replaceLane(self: F32x4, k: Int64, x: Float32) -> F32x4
```

The same vector with lane `k` set to `x`.

## I32x4.lane

```vyrn
fn I32x4.lane(self: I32x4, k: Int64) -> Int32
```

Lane `k`.

## I32x4.replaceLane

```vyrn
fn I32x4.replaceLane(self: I32x4, k: Int64, x: Int32) -> I32x4
```

The same vector with lane `k` set to `x`.

## F64x2.lane

```vyrn
fn F64x2.lane(self: F64x2, k: Int64) -> Float64
```

Lane `k`.

## F64x2.replaceLane

```vyrn
fn F64x2.replaceLane(self: F64x2, k: Int64, x: Float64) -> F64x2
```

The same vector with lane `k` set to `x`.

## Mask32x4.lane

```vyrn
fn Mask32x4.lane(self: Mask32x4, k: Int64) -> Bool
```

Lane `k`: whether the comparison held there.

## Mask32x4.anyTrue

```vyrn
fn Mask32x4.anyTrue(self: Mask32x4) -> Bool
```

Whether any lane is set.

## Mask32x4.allTrue

```vyrn
fn Mask32x4.allTrue(self: Mask32x4) -> Bool
```

Whether every lane is set.

## Mask64x2.lane

```vyrn
fn Mask64x2.lane(self: Mask64x2, k: Int64) -> Bool
```

Lane `k`: whether the comparison held there.

## Mask64x2.anyTrue

```vyrn
fn Mask64x2.anyTrue(self: Mask64x2) -> Bool
```

Whether any lane is set.

## Mask64x2.allTrue

```vyrn
fn Mask64x2.allTrue(self: Mask64x2) -> Bool
```

Whether every lane is set.
