# std/scene

Draws triangles on a GPU into a window, with shaders that are functions of the program.

A pipeline is made of two functions before the first frame. The first places a corner of a
triangle, and the second colors a pixel inside it. Each draw hands them one record.

## Placed

```vyrn
protocol Placed { fn place(self) -> Vec4 }
```

A type whose value has a place on the screen: what the function for a corner answers.

### `fn place(self) -> Vec4`

The place, seen by a [`View`](#view) or made with [`flat`](#flat).

## Pixel

```vyrn
type Pixel = { x: Float32, y: Float32, front: Bool }
```

A pixel, as the function that colors it gets it: where it is, in pixels from the top left, and
whether the triangle shows its front there.

## Pixel.dx

```vyrn
fn Pixel.dx(self: Pixel, v: Float32) -> Float32
```

How much `v` grows from this pixel to the next on the right. It is 0 on the CPU. The GPU
compares pixels side by side, so a slope inside an `if`, or after one that
returns, is refused.

## Pixel.dy

```vyrn
fn Pixel.dy(self: Pixel, v: Float32) -> Float32
```

How much `v` grows from this pixel to the next below.

## Ink

```vyrn
type Ink = { color: Vec3, alpha: Float32, kept: Bool }
```

The color of a pixel, or none.

## ink

```vyrn
fn ink(color: Vec3, alpha: Float32 = 1) -> Ink
```

The color `color`, its parts from 0 to 1 in linear light. `alpha` counts in a pipeline that is
`seeThrough` or `glowing`.

## nothing

```vyrn
fn nothing() -> Ink
```

No color: the pixel keeps what it had.

## Style

```vyrn
type Style = { bits: Int32 }
```

How a pipeline draws. See [`solid`](#solid).

## solid

```vyrn
fn solid() -> Style
```

Triangles that hide what is behind them, drawn if their corners run against the clock.

## Style.seeThrough

```vyrn
fn Style.seeThrough(self: Style) -> Style
```

Mixed with what is behind, by its alpha. Draw such things last, the farthest first.

## Style.glowing

```vyrn
fn Style.glowing(self: Style) -> Style
```

Added to what is behind, as light is.

## Style.bothSides

```vyrn
fn Style.bothSides(self: Style) -> Style
```

Drawn from both sides.

## Style.onTop

```vyrn
fn Style.onTop(self: Style) -> Style
```

Drawn over everything before it, near or far.

## Pipeline

```vyrn
type Pipeline<S, C> = { scene: Int64, at: Int32 }
```

Two shaders and how they draw, ready to use. `S` is the record each draw hands them, and `C`
what a corner hands to the pixels.

## SceneRefused

```vyrn
type SceneRefused = { why: String }
```

Why there is no renderer or no pipeline.

## Sync

```vyrn
type Sync = "on" | "latest" | "off"
```

When a frame is shown. `on` waits for the screen, so no picture tears. `latest` also shows only
whole pictures, but draws as many as the GPU can. `off` shows each at once, and it may tear.

## Samples

```vyrn
type Samples = Int64 where value == 1 || value == 2 || value == 4 || value == 8
```

How many samples of a pixel are taken, which smooths the edges of triangles.

## Renderer

```vyrn
type Renderer = { at: Int64, window: Int64 }
```

Draws on a GPU, into a window or into a picture of its own.

## Renderer.of

```vyrn
fn Renderer.of(gpu: Gpu, window: Window, samples: Samples = 4, sync: Sync = "on") -> Result<Renderer, SceneRefused>
```

A renderer that draws into `window`, which must live as long. `window.show` is false from here on.

## Renderer.hidden

```vyrn
fn Renderer.hidden(gpu: Gpu, wide: Int64 where value > 0, high: Int64 where value > 0, samples: Samples = 4) -> Result<Renderer, SceneRefused>
```

A renderer that draws `wide` by `high` pixels no window shows. `pixels` reads them.

## Renderer.pipeline

```vyrn
fn Renderer.pipeline<S, C>(self: Renderer, corner: fn(S, Int64) -> C, color: fn(S, C, Pixel) -> Ink, style: Style = solid(..)) -> Result<Pipeline<S, C>, SceneRefused>
```

Makes a pipeline, which takes the driver some milliseconds, up to about 100, so do it before the first frame.

## Renderer.next

```vyrn
fn Renderer.next(self: Renderer) -> Option<Frame>
```

The next frame, which is shown when the program lets go of it. This waits while the GPU is
two frames behind. `None` if the GPU failed: `failure` says why.

## Renderer.failure

```vyrn
fn Renderer.failure(self: Renderer) -> String
```

Why the last call failed.

## Renderer.sync

```vyrn
fn Renderer.sync(self: Renderer) -> Sync
```

The way frames are shown, which is `on` if the screen has no other.

## Renderer.samples

```vyrn
fn Renderer.samples(self: Renderer) -> Int64
```

The samples of a pixel, fewer than asked if the GPU takes no more.

## Renderer.pixels

```vyrn
fn Renderer.pixels(self: Renderer) -> Option<Array<UInt32>>
```

The last frame of a `hidden` renderer, `0xRRGGBB` for each pixel. `None` for one with a window.

## Frame

```vyrn
type Frame = { scene: Int64, wide: Int64, high: Int64, seconds: Float64, step: Float32 }
```

One picture being drawn. `step` is the seconds since the frame before, and `seconds` those since the first.

## Frame.background

```vyrn
fn Frame.background(self: Frame, color: Vec3) -> Unit
```

Fills the frame with `color`, over what was drawn. It is black otherwise.

## Frame.draw

```vyrn
fn Frame.draw<S, C>(self: Frame, pipeline: Pipeline<S, C>, corners: Int64 where value >= 0, s: S) -> Unit
```

Draws the triangles of corners 0 to `corners - 1`, three each, and hands `s` to both shaders.

## Frame.ratio

```vyrn
fn Frame.ratio(self: Frame) -> Float32
```

Its width divided by its height.

## View

```vyrn
type View = { right: Vec4, up: Vec4, deep: Vec4, away: Vec4 }
```

Where a scene is looked at from. A shader calls `place`.

## View.from

```vyrn
fn View.from(eye: Vec3, at: Vec3, up: Vec3, degrees: Float64, ratio: Float32, near: Float32 = 0.1) -> View
```

What an eye at `eye` sees that looks at `at`, `degrees` from the bottom to the top of the
frame. `ratio` is the frame's. What is nearer than `near` is cut off. Nothing is too far.

## View.flat

```vyrn
fn View.flat(eye: Vec3, at: Vec3, up: Vec3, wide: Float32, high: Float32, deep: Float32) -> View
```

The same with nothing smaller in the distance, as light of the sun falls: `wide` by `high` around
`at`, and `deep` beyond `eye`.

## View.place

```vyrn
fn View.place(self: View, p: Vec3) -> Vec4
```

The place of the point `p` on the screen.

## flat

```vyrn
fn flat(x: Float32, y: Float32) -> Vec4
```

A place on the screen by itself, for a picture with no depth: `x` from -1 on the left to 1, `y` from
-1 at the bottom to 1.
