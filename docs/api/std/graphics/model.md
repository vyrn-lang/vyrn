# std/graphics/model

A 3D model as plain data: its corners, its looks, the limbs that move them and its motions. A reader of
a file format makes one, and shaders draw it.

## Bones

```vyrn
type Bones = Array<Transform<Float32, 3>>
```

The bones of all models in a draw, one model after another, as a shader reads them.

## Limb

```vyrn
type Limb = { pose: Pose, size: Vec3 }
```

A limb against the one that carries it. `size` stretches along its own three axes.

## ModelCorner

```vyrn
type ModelCorner = { at: Vec3, normal: Vec3, u: Float32, v: Float32, look: Int32, bones: Vec<Int32, 4>, pull: Vec4 }
```

A corner of a triangle. Up to four bones pull at it, each with its part of 1.

## Look

```vyrn
type Look = { color: Vec3, alpha: Float32, metal: Float32, rough: Float32, glow: Vec3, colors: Int64, surface: Int64, bumps: Int64, glows: Int64, shade: Int64, cut: Float32, seeThrough: Bool, bothSides: Bool, tiled: Bool }
```

How a surface looks. A picture is a number in `pictures`, or -1, and counts times the number beside
it: `colors` times `color` and `alpha`, the blue of `surface` times `metal` and its green times
`rough`, and `glows` times `glow`. `bumps` holds the directions of a normal map, and `shade` how
much light from around reaches the surface.

What is less than `cut` of its alpha is a hole. `tiled` pictures start again outside 0 to 1, and the
others go on with their edge.

## look

```vyrn
fn look(color: Vec3, metal: Float32 = 0, rough: Float32 = 0.6) -> Look
```

A surface of one color and no pictures.

## solidModel

```vyrn
fn solidModel(corners: consume Array<ModelCorner>, order: consume Array<Int32>, looks: consume Array<Look>, pictures: consume Array<Image> = [..]) -> Result<Model, ModelRefused>
```

A model of one piece that no bone moves, as a file without limbs and motions gives it.

## corner

```vyrn
fn corner(at: Vec3, normal: Vec3, u: Float32 = 0, v: Float32 = 0, look: Int32 = 0) -> ModelCorner
```

A corner that follows the first bone alone.

## Bone

```vyrn
type Bone = { limb: Int64, back: Transform<Float32, 3> }
```

A bone: the limb it follows, and the way from the corners to it.

## Steps

```vyrn
type Steps = "line" | "step" | "curve"
```

How a track goes from one of its values to the next.

## Moves

```vyrn
type Moves = "move" | "turn" | "size"
```

What a track changes of a limb.

## Track

```vyrn
type Track = { limb: Int64, moves: Moves, steps: Steps, times: Array<Float32>, values: Array<Vec4> }
```

One limb's way through a motion: places, turns or sizes at times that grow.

## Motion

```vyrn
type Motion = { name: String, seconds: Float32, tracks: Array<Track> }
```

## Joint

```vyrn
type Joint = { name: String, up: Int64, rest: Limb }
```

A name of a limb, and the limb that carries it: an earlier one, or -1.

## ModelParts

```vyrn
type ModelParts = { corners: Array<ModelCorner>, order: Array<Int32>, looks: Array<Look>, joints: Array<Joint>, bones: Array<Bone>, motions: Array<Motion>, pictures: Array<Image> }
```

A model as a reader of a format fills it in. `model` checks it once.

## Model

```vyrn
type Model = { inner: ModelParts }
```

A model whose every number names something it has: a corner, a bone, a limb, a look or a picture.

## ModelRefused

```vyrn
type ModelRefused = { place: String, why: String }
```

Why a file is no model, and where in it the reason is.

## among

```vyrn
fn among(i: Int64, n: Int64) -> Bool
```

## model

```vyrn
fn model(parts: consume ModelParts) -> Result<Model, ModelRefused>
```

The model of `parts`, or the first of its numbers that names nothing.

## Stance

```vyrn
type Stance = { limbs: Array<Limb> }
```

Where each limb is at one moment, against the limb that carries it.

## limb

```vyrn
fn limb(pose: Pose, size: Vec3) -> Limb
```

## Limb.transform

```vyrn
fn Limb.transform(self: Limb) -> Transform<Float32, 3>
```

The limb as one value that takes its own places to those of the limb that carries it.

## Limb.mix

```vyrn
fn Limb.mix(self: Limb, other: Limb, k: Float32) -> Limb
```

## Track.at

```vyrn
fn Track.at(self: Track, t: Float32) -> Vec4
```

The value at `t`. Before the first time it is the first value, and after the last the last.

## Model.parts

```vyrn
fn Model.parts(self: Model) -> read ModelParts
```

The parts of the model, to read in place.

## Model.rest

```vyrn
fn Model.rest(self: Model) -> Stance
```

The model as its file has it, in no motion.

## Model.motion

```vyrn
fn Model.motion(self: Model, name: String) -> Option<Int64>
```

## Model.joint

```vyrn
fn Model.joint(self: Model, name: String) -> Option<Int64>
```

## Model.moving

```vyrn
fn Model.moving(self: Model, motion: Int64, seconds: Float32) -> Stance
```

The stance `seconds` into a motion, which starts again at its end.

## Model.spread

```vyrn
fn Model.spread(self: Model, stance: Stance, base: Limb) -> Bones
```

Where each limb takes its own axes, if `base` carries the model.

## Model.limbAt

```vyrn
fn Model.limbAt(self: Model, stance: Stance, base: Limb, limb: Int64) -> Pose
```

Where a limb is in the world, for a thing that it carries.

## Model.put

```vyrn
fn Model.put(self: Model, out: modify Bones, stance: Stance, base: Limb) -> Unit
```

Adds what the shader of one model in the world reads: one transform for each bone.

## Stance.mix

```vyrn
fn Stance.mix(self: Stance, other: Stance, k: Float32) -> Stance
```

The part `k` of the way to another stance, as from a walk to a run.
