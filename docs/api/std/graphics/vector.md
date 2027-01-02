# std/graphics/vector

Points, directions and colors: one type `Vec<T, N>` of `N` numbers, for the CPU, a kernel or a shader.

A list of numbers is a vector wherever one is expected: `let up: Vec3 = [0.0, 1.0, 0.0]`.

## Vec

```vyrn
type Vec<T, N: UInt32> = { parts: Array<T, N> }
```

`N` numbers of the type `T`. `v.x`, `v.y`, `v.z` and `v.w` are the first four, and a vector has
only those its size holds: `v.z` of a `Vec2` is refused when the program is checked.

## Vec2

```vyrn
type Vec2 = Vec<Float32, 2>
```

A pair, such as a place in a picture.

## Vec3

```vyrn
type Vec3 = Vec<Float32, 3>
```

A place or a direction in space, or a color as its red, green and blue.

## Vec4

```vyrn
type Vec4 = Vec<Float32, 4>
```

A place with its divisor `w`, or a color with its alpha.

## Vec.x

```vyrn
fn Vec.x<T, N: UInt32>(modify self: Vec<T, N>) -> modify T
```

## Vec.y

```vyrn
fn Vec.y<T, N: UInt32>(modify self: Vec<T, N>) -> modify T
```

## Vec.z

```vyrn
fn Vec.z<T, N: UInt32>(modify self: Vec<T, N>) -> modify T
```

## Vec.w

```vyrn
fn Vec.w<T, N: UInt32>(modify self: Vec<T, N>) -> modify T
```

## Vec.min

```vyrn
fn Vec.min<T, N: UInt32>(self: Vec<T, N>, other: Vec<T, N>) -> Vec<T, N>
```

The lesser of each part and the same part of `other`.

## Vec.max

```vyrn
fn Vec.max<T, N: UInt32>(self: Vec<T, N>, other: Vec<T, N>) -> Vec<T, N>
```

The greater of each part and the same part of `other`.

## Vec.times

```vyrn
fn Vec.times<T, N: UInt32>(self: Vec<T, N>, other: Vec<T, N>) -> Vec<T, N>
```

Each part times the same part of `other`, as a colored light does with a color.

## Vec.dot

```vyrn
fn Vec.dot<T, N: UInt32>(self: Vec<T, N>, other: Vec<T, N>) -> T
```

Above 0 if both point to one side. That of two unit vectors is the cosine of their angle.

## Vec.mix

```vyrn
fn Vec.mix<T, N: UInt32>(self: Vec<T, N>, other: Vec<T, N>, k: T) -> Vec<T, N>
```

The vector the part `k` of the way to `other`.

## Vec.all

```vyrn
fn Vec.all<T, N: UInt32>(x: T) -> Vec<T, N>
```

The vector whose parts are all `x`.

## Vec.length

```vyrn
fn Vec.length<T, N: UInt32>(self: Vec<T, N>) -> T
```

The root of `self.dot(self)`, so as a `Float32` it is an infinity from about 1.8e19 up, and
loses its digits below about 1e-19.

## Vec.unit

```vyrn
fn Vec.unit<T, N: UInt32>(self: Vec<T, N>) -> Vec<T, N>
```

The vector of length 1 that points the same way. That of a vector of length 0 is not a number.

## Vec.cross

```vyrn
fn Vec.cross<T>(self: Vec<T, 3>, other: Vec<T, 3>) -> Vec<T, 3>
```

The vector at a right angle to both. It points to the viewer if `other` is a turn of `self` against the clock.
