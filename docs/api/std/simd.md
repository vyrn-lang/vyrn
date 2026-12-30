# std/simd

`Simd<T, N>`, `N` numbers of type `T` that one instruction computes with,
and `Simd<Bool, N>`, the mask that comparing two vectors gives.

Here are the methods of a vector. Its functions are on the type name, as in
`Simd<Float32, 4>.splat(x)`: `of`, `splat`, `load`, `store`, `min`, `max`,
`sqrt`, `ceil`, `floor`, `trunc` and `nearest`. A constant lane index past
`N` is refused, and any other is checked as an array index is.

## Simd.lane

```vyrn
fn Simd.lane<T, N: UInt32>(self: Simd<T, N>, k: Int64) -> T
```

Lane `k`. In a mask, whether the comparison held there.

## Simd.replaceLane

```vyrn
fn Simd.replaceLane<T, N: UInt32>(self: Simd<T, N>, k: Int64, x: T) -> Simd<T, N>
```

The same vector with lane `k` set to `x`.

## Simd.total

```vyrn
fn Simd.total<T, N: UInt32>(self: Simd<T, N>) -> T
```

The lanes added in order, lane 0 first.

## Simd.anyTrue

```vyrn
fn Simd.anyTrue<N: UInt32>(self: Simd<Bool, N>) -> Bool
```

Whether any lane is set.

## Simd.allTrue

```vyrn
fn Simd.allTrue<N: UInt32>(self: Simd<Bool, N>) -> Bool
```

Whether every lane is set.

## Simd.select

```vyrn
fn Simd.select<N: UInt32, T>(self: Simd<Bool, N>, a: Simd<T, N>, b: Simd<T, N>) -> Simd<T, N>
```

The lane of `a` where this lane is set, and the lane of `b` elsewhere.
