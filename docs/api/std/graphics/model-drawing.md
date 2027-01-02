# std/graphics/model-drawing

A 3D model on the GPU, for the shaders of a program to read: a field of the record that a draw hands
over.

`shown` puts a model there once. In the shader of a corner, `model.corner(..)` moves the corner as the
bones say. In the shader of a pixel, `model.matter(s, pixel)` is what the surface is made of, and
`matter.lit(..)` is the light that comes from it, or the program works with the color itself.

Parts that are see-through, such as glass, need a draw of their own after everything solid:
`model.glass` corners that `model.glassCorner(..)` places, with a pipeline of the style
`solid().seeThrough()`. They are not sorted, so one part behind another may look wrong.

## ShownModel

```vyrn
type ShownModel = { all: DeviceArray<ModelCorner>, order: DeviceArray<Int32>, coats: Array<Coat>, corners: Int64, glass: Int64, bones: Int64 }
```

A model that stays in the GPU's memory. A draw of it needs `corners`, and one of its see-through
parts `glass` more. `bones` is how many of `bones` one model in the world reads.

## ModelSurface

```vyrn
type ModelSurface = { at: Vec4, world: Vec3, normal: Vec3, u: Float32, v: Float32, coat: Int32 }
```

A corner of a model in the world, which the pixels between the corners get.

## Matter

```vyrn
type Matter = { there: Bool, color: Vec3, alpha: Float32, metal: Float32, rough: Float32, glow: Vec3, shade: Float32, normal: Vec3 }
```

What a surface is made of at one pixel. Where it is not `there`, a picture cuts a hole into it, and
the shader answers `nothing()`.

## Light

```vyrn
type Light = { toward: Vec3, sun: Vec3, sky: Vec3, ground: Vec3 }
```

Light from one side, such as the sun's, and from all around. `toward` points to the sun.

## shown

```vyrn
fn shown<F>(gpu: Gpu<F>, renderer: Renderer, model: Model) -> Result<ShownModel, SceneRefused>
```

Puts a model into the GPU's memory.

## ShownModel.corner

```vyrn
fn ShownModel.corner(self: ShownModel, i: Int64, bones: Bones, first: Int64, view: View) -> ModelSurface
```

The corner `i` of a model whose bones start at `first` in `bones`.

## ShownModel.glassCorner

```vyrn
fn ShownModel.glassCorner(self: ShownModel, i: Int64, bones: Bones, first: Int64, view: View) -> ModelSurface
```

The corner `i` of the see-through parts, as `corner` gives those of the others.

## ShownModel.matter

```vyrn
fn ShownModel.matter(self: ShownModel, s: ModelSurface, pixel: Pixel) -> Matter
```

What the model is made of at `pixel`.

## Matter.lit

```vyrn
fn Matter.lit(self: Matter, world: Vec3, eye: Vec3, light: Light, sunlit: Float32 = 1) -> Vec3
```

The light that reaches an eye at `eye` from the surface at `world`. `sunlit` is the part of the sun
that no shadow takes.
