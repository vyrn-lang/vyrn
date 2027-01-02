---
title: "Draw in 3D"
description: "Draw triangles on the GPU, with shaders written as ordinary functions."
group: "Other systems"
order: 6
---

## Draw a triangle {#triangle}

Two functions describe a shape. One places its corners, and the other colours its pixels. Both run on the GPU:

[triangle](../../guide/triangle.vyrn)

1. `type Scene` What the program hands to the GPU for each picture. Arrays are allowed.
2. `type Corner` What a corner hands to the pixels. Between the corners its numbers are blended.
3. `fn place(self)` Where the corner is in the window. Left and bottom are -1, right and top are 1.
4. `fn corner(scene` Called with 0, 1, 2 and so on. Three corners are a triangle, in the order against the clock.
5. `fn color(scene` Called for each pixel inside the triangle.
6. `renderer.pipeline(corner, color)` Prepares both functions for the GPU. Do this once, before the first picture.
7. `renderer.next()` The next picture, when the screen is ready for it.
8. `frame.draw(pipeline, 3, scene)` Draws 3 corners.

## Look from a camera {#camera}

`View.from` is a camera. Its `place` turns a place in the world into a place in the window:

```vyrn
let eye = vec3(0.0, -7.0, 4.5)
let view = View.from(eye, vec3(0.0, 0.0, 0.0), vec3(0.0, 0.0, 1.0), 50.0, frame.ratio())
```

The numbers are the place of the camera, what it looks at, which way is up, how many degrees it sees from bottom to top, and the shape of the window.

## Change how a shape is drawn {#style}

`renderer.pipeline` takes a style as its third argument:

| Style | Effect |
| --- | --- |
| `solid()` | hides what is behind it. This is the default |
| `solid().seeThrough()` | mixes with what is behind it, by the `alpha` of the colour |
| `solid().glowing()` | adds its light to what is behind it |
| `solid().bothSides()` | also draws triangles seen from behind |
| `solid().onTop()` | ignores what is in front of it |

## Use pictures {#pictures}

`renderer.picture(pixels, across)` puts a picture on the GPU. A colour function reads it with `at`:

```vyrn
fn wood(scene: Scene, c: Corner, pixel: Pixel) -> Ink {
    let w = scene.planks.at(c.across, c.down, pixel)
    return ink(vec3(w.x, w.y, w.z))
}
```

`renderer.target(wide, high)` is a picture to draw into, and `frame.into(target, color)` starts it. Shadows and mirrors work this way.

## A complete game {#game}

[Rocks](https://github.com/vyrn-lang/vyrn/tree/main/examples/rocks) is a small game with shadows. Its rules, its shaders and its loop are three files.

[3D models](/guide/models.html) come from files. Physics is not part of std.
