# std/graphics/vector

Points, directions and colors of two to four `Float32`, for the CPU, a kernel or a shader. `v * k` makes each part of `v` `k` times as large.

## Vector

```vyrn
protocol Vector { fn part(self, i: Int64) -> Float32; fn of(f: fn(Int64) -> Float32) -> Self }
```

What the shapes of `std/geometry` ask of a place: `Vec2` is one in a plane and `Vec3` one in space. A
program's own type may be one too.

### `fn part(self, i: Int64) -> Float32`

Part `i`, from 0.

### `fn of(f: fn(Int64) -> Float32) -> Self`

The place whose part `i` is `f(i)`.

## Vec2

```vyrn
type Vec2 = { x: Float32, y: Float32 }
```

A pair, such as a place in a picture.

## Vec3

```vyrn
type Vec3 = { x: Float32, y: Float32, z: Float32 }
```

A place or a direction in space, or a color as its red, green and blue.

## Vec4

```vyrn
type Vec4 = { x: Float32, y: Float32, z: Float32, w: Float32 }
```

A place with its divisor `w`, or a color with its alpha.

## vec2

```vyrn
fn vec2(x: Float32, y: Float32) -> Vec2
```

## vec3

```vyrn
fn vec3(x: Float32, y: Float32, z: Float32) -> Vec3
```

## vec4

```vyrn
fn vec4(x: Float32, y: Float32, z: Float32, w: Float32) -> Vec4
```

## Vec2.times

```vyrn
fn Vec2.times(self: Vec2, other: Vec2) -> Vec2
```

Each part times the same part of `other`, as a colored light does with a color.

## Vec2.dot

```vyrn
fn Vec2.dot(self: Vec2, other: Vec2) -> Float32
```

## Vec2.length

```vyrn
fn Vec2.length(self: Vec2) -> Float32
```

## Vec2.unit

```vyrn
fn Vec2.unit(self: Vec2) -> Vec2
```

The vector of length 1 that points the same way. That of a vector of length 0 is not a number.

## Vec2.mix

```vyrn
fn Vec2.mix(self: Vec2, other: Vec2, k: Float32) -> Vec2
```

The vector the part `k` of the way to `other`.

## Vec3.times

```vyrn
fn Vec3.times(self: Vec3, other: Vec3) -> Vec3
```

Each part times the same part of `other`, as a colored light does with a color.

## Vec3.dot

```vyrn
fn Vec3.dot(self: Vec3, other: Vec3) -> Float32
```

Above 0 if both point to one side. That of two unit vectors is the cosine of their angle.

## Vec3.cross

```vyrn
fn Vec3.cross(self: Vec3, other: Vec3) -> Vec3
```

The vector at a right angle to both. It points to the viewer if `other` is a turn of `self` against the clock.

## Vec3.length

```vyrn
fn Vec3.length(self: Vec3) -> Float32
```

## Vec3.unit

```vyrn
fn Vec3.unit(self: Vec3) -> Vec3
```

The vector of length 1 that points the same way. That of a vector of length 0 is not a number.

## Vec3.mix

```vyrn
fn Vec3.mix(self: Vec3, other: Vec3, k: Float32) -> Vec3
```

The vector the part `k` of the way to `other`.

## Vec4.times

```vyrn
fn Vec4.times(self: Vec4, other: Vec4) -> Vec4
```

Each part times the same part of `other`, as a colored light does with a color.

## Vec4.dot

```vyrn
fn Vec4.dot(self: Vec4, other: Vec4) -> Float32
```

## Vec4.mix

```vyrn
fn Vec4.mix(self: Vec4, other: Vec4, k: Float32) -> Vec4
```

The vector the part `k` of the way to `other`.
