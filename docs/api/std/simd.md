# std/simd

`Simd<T, N>`, `N` numbers of type `T` that one instruction computes with,
and `SimdMask<N>`, which comparing two vectors gives.

Here are the methods of a vector. Its functions are on the type name, as in
`Simd<Float32, 4>.splat(x)`: `of`, `splat`, `load`, `store`, `min`, `max`,
`sqrt`, `ceil`, `floor`, `trunc` and `nearest`. A constant lane index past
`N` is refused, and any other is checked as an array index is.

## Simd

```vyrn
intrinsic type Simd<T, N: UInt32> where sizeOf<T>() * N == 16 || sizeOf<T>() * N == 32 || sizeOf<T>() * N == 64
```

`N` lanes of `T`, which fill 16, 32 or 64 bytes: `Simd<Float32, 4>`,
`Simd<UInt8, 32>`, `Simd<Float64, 8>`. An instruction computes with 16 bytes,
so an operation on 32 is two and one on 64 is four.

## SimdMask

```vyrn
intrinsic type SimdMask<N: UInt32> where N == 2 || N == 4 || N == 8 || N == 16 || N == 32 || N == 64
```

What comparing two vectors of `N` lanes gives: one answer for each lane.

## Simd.lane

```vyrn
fn Simd.lane<T, N: UInt32>(self: Simd<T, N>, k: Int64) -> T
```

Lane `k`.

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

## SimdMask.lane

```vyrn
fn SimdMask.lane<N: UInt32>(self: SimdMask<N>, k: Int64) -> Bool
```

Whether the comparison held in lane `k`.

## SimdMask.anyTrue

```vyrn
fn SimdMask.anyTrue<N: UInt32>(self: SimdMask<N>) -> Bool
```

Whether any lane is set.

## SimdMask.allTrue

```vyrn
fn SimdMask.allTrue<N: UInt32>(self: SimdMask<N>) -> Bool
```

Whether every lane is set.

## SimdMask.select

```vyrn
fn SimdMask.select<N: UInt32, T>(self: SimdMask<N>, a: Simd<T, N>, b: Simd<T, N>) -> Simd<T, N>
```

The lane of `a` where this lane is set, and the lane of `b` elsewhere.
