# std/graphics/pose

Where a thing is and which way it is turned, for a model, a body, a sound or a camera.

One rule holds for all of them: distances are meters, `x` is left, `y` is up and `z` is ahead. A model in
a glTF file faces the same way.

## Turn

```vyrn
type Turn = { parts: Vec4 }
```

A turn in space. Its four numbers always have the length 1, so they are not open to a program.

## Pose

```vyrn
type Pose = { at: Vec3, turn: Turn }
```

A place and a turn. A pose has no size, since a body or a sound has none.

## pose

```vyrn
fn pose(at: Vec3, turn: Turn = none(..)) -> Pose
```

The pose at `at`, not turned if `turn` is left out.

## Turn.none

```vyrn
fn Turn.none() -> Turn
```

No turn.

## Turn.around

```vyrn
fn Turn.around(axis: Vec3, degrees: Float32) -> Turn
```

The turn by `degrees` around `axis`, against the clock if `axis` points to the viewer. No turn if
`axis` has no direction.

## Turn.of

```vyrn
fn Turn.of(numbers: Vec4) -> Turn
```

The turn of the four numbers of a file, `x`, `y`, `z` and `w`, whose length may be a little off 1.
No turn if they have no length to divide by: all are 0, or one is no number or beyond `Float32`.

## Turn.numbers

```vyrn
fn Turn.numbers(self: Turn) -> Vec4
```

## Turn.axis

```vyrn
fn Turn.axis(self: Turn) -> Vec3
```

## Turn.apply

```vyrn
fn Turn.apply(self: Turn, v: Vec3) -> Vec3
```

The direction `v` after the turn.

## Turn.axes

```vyrn
fn Turn.axes(self: Turn) -> (Vec3, Vec3, Vec3)
```

Where the turn takes the three axes, for which `turnOf` is the way back.

## Turn.then

```vyrn
fn Turn.then(self: Turn, next: Turn) -> Turn
```

This turn and then `next`.

## Turn.back

```vyrn
fn Turn.back(self: Turn) -> Turn
```

The turn that undoes this one.

## Turn.mix

```vyrn
fn Turn.mix(self: Turn, other: Turn, k: Float32) -> Turn
```

The turn the part `k` of the way to `other`, on the shorter way, at an even speed.

## Pose.looking

```vyrn
fn Pose.looking(eye: Vec3, at: Vec3, up: Vec3) -> Pose
```

At `eye`, and turned so that `at` is ahead. Straight up or down `up` does not say which way the
top goes, so one is chosen. Not turned if `at` is `eye`.

## Pose.point

```vyrn
fn Pose.point(self: Pose, p: Vec3) -> Vec3
```

The place in the world of `p`, a place as this thing sees it.

## Pose.local

```vyrn
fn Pose.local(self: Pose, p: Vec3) -> Vec3
```

The place as this thing sees it of `p`, a place in the world.

## Pose.ahead

```vyrn
fn Pose.ahead(self: Pose) -> Vec3
```

## Pose.up

```vyrn
fn Pose.up(self: Pose) -> Vec3
```

## Pose.on

```vyrn
fn Pose.on(self: Pose, base: Pose) -> Pose
```

The pose in the world of a thing that `base` carries: `lamp.on(car)`.

## Pose.mix

```vyrn
fn Pose.mix(self: Pose, other: Pose, k: Float32) -> Pose
```

The pose the part `k` of the way to `other`, such as between two steps of a simulation.

## turnOf

```vyrn
fn turnOf(x: Vec3, y: Vec3, z: Vec3) -> Turn
```

The turn that takes the three axes to `x`, `y` and `z`, which stand at right angles.
