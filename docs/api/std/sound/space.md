# std/sound/space

The rooms, walls and doors that a mixer of `std/sound` sends its sounds through.

A program lists what stands in its world and of what material it is. `mixer.goThrough(space)` then
sends rays from the listener's head. They find how each sound arrives: straight, around a corner,
through a door or through a wall, and how long it echoes. No room is described as such.

```vyrn
import { Box } from "std/geometry"
import { Turn, pose } from "std/graphics/pose"
import { Mixer } from "std/sound"
import { SoundMaterial, Solid, Space } from "std/sound/space"

fn enter(mixer: modify Mixer) -> Solid {
    let mut space = Space.of()
    space.add(Box { low: [-5.0, -0.2, 0.0], high: [5.0, 0.0, 8.0] }, SoundMaterial.wood())
    space.add(Box { low: [-5.0, 0.0, 8.0], high: [0.0, 3.0, 8.2] }, SoundMaterial.brick())
    let door = space.add(
        Box { low: [0.0, 0.0, 0.0], high: [1.0, 2.1, 0.05] },
        SoundMaterial.wood(),
        pose([0.0, 0.0, 8.0]),
    )
    mixer.goThrough(space)
    return door
}

fn open(mixer: modify Mixer, door: Solid) {
    mixer.moveSolid(door, pose([0.0, 0.0, 8.0], Turn.around([0.0, 1.0, 0.0], 90.0)))
}
```

Places are meters, as for the mixer. Simple shapes are enough: a wall is a box, and a chair is not
heard. The mixer looks around 20 times a second, so a door is heard to open a moment after it does.

## SoundMaterial

```vyrn
type SoundMaterial = { soak: Vec3, pass: Vec3 }
```

The share of a sound's energy for low, middle and high tones: 250 Hz, 1 kHz and 4 kHz. `soak` is what
a surface takes at each bounce, and `pass` what comes through to the other side. Each is from 0 to 1, and
a space takes one beyond as the nearer of these.

## SoundMaterial.concrete

```vyrn
fn SoundMaterial.concrete() -> SoundMaterial
```

## SoundMaterial.brick

```vyrn
fn SoundMaterial.brick() -> SoundMaterial
```

## SoundMaterial.plaster

```vyrn
fn SoundMaterial.plaster() -> SoundMaterial
```

## SoundMaterial.wood

```vyrn
fn SoundMaterial.wood() -> SoundMaterial
```

## SoundMaterial.carpet

```vyrn
fn SoundMaterial.carpet() -> SoundMaterial
```

## SoundMaterial.curtain

```vyrn
fn SoundMaterial.curtain() -> SoundMaterial
```

## SoundMaterial.grass

```vyrn
fn SoundMaterial.grass() -> SoundMaterial
```

## SolidShape

```vyrn
type SolidShape = Box<Float32, 3> | Ball<Float32, 3> | Capsule<Float32, 3> | Triangle<Float32>
```

A shape that stands in a space. Triangles are the surface of a closed body: their normals point out of it.

## Solid

```vyrn
type Solid = { n: Int64 where value >= 0 }
```

A solid of a space, to move it with `mixer.moveSolid`.

## Space

```vyrn
type Space = { walls: Array<Wall> }
```

What stands in the world.

## Space.of

```vyrn
fn Space.of() -> Space
```

A space with nothing in it: sounds go straight and nothing echoes.

## Space.add

```vyrn
fn Space.add(modify self: Space, form: consume SolidShape, of: SoundMaterial, at: Pose = pose(..)) -> Solid
```

Adds a solid. Its shape is turned and moved by `at`, so a door is a box with its hinge at 0.
