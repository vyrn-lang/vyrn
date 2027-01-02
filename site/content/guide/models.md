---
title: "3D models"
description: "Load glTF models with their materials and motions, and draw them."
group: "Other systems"
order: 7
---

## Draw a model {#draw}

glTF is the common format for 3D models. A `.glb` file holds the shape, the materials, the pictures and the motions. This program shows a fox that walks:

[model](../../guide/model.vyrn)

1. `openModel("fox.glb")` Reads the file. `.gltf` files with separate data and pictures work too.
2. `shown(gpu, renderer, fox)` Puts the shape and the pictures on the GPU, once.
3. `world.fox.corner(` Places one corner of the model. Your own function decides what else happens to it.
4. `world.fox.matter(` The color, the roughness and the rest of the material at this pixel.
5. `matter.lit(` The light that reaches the eye. Write your own function here for another look.
6. `let place` Where the model stands, its turn, and its size. This file is in centimeters, so its size is 0.01.
7. `fox.moving(walk, seconds)` The stance at this time. A motion starts again when it ends.
8. `fox.put(world.bones` Writes what the GPU needs for one fox in this stance.

The numbers are in meters. `y` is up and `z` is ahead, so `x` is to the left.

## Mix two motions {#mix}

`mix` gives a stance between two others. With `0.3`, the fox mostly walks and runs a little:

```vyrn
let walking = fox.moving(walk, seconds)
let running = fox.moving(run, seconds)
let stance = walking.mix(running, 0.3)
```

## Let the build check the names {#names}

`modelNames` reads the file during the build. A misspelled name is then a build error:

```vyrn
import { joint, motion } from modelNames("./fox.glb")

let walk = motion("Walk")
```

## Put something in a hand {#hold}

`limbAt` is where one limb is. Draw the other model there:

```vyrn
let head = fox.limbAt(stance, place, joint("b_Head_05"))
```

## Glass and holes {#glass}

Materials can be see-through, or have holes such as the gaps between leaves:

- For holes, leave out the pixels that are not there: `if !matter.there { return nothing() }`.
- For see-through parts, draw `world.fox.glass` corners after everything else. Use `world.fox.glassCorner` and the style `solid().seeThrough()`, and give `matter.alpha` to `ink`.

See-through parts are drawn in the order of the file. Two of them in one place can look wrong from behind.

## Many models at once {#many}

`put` adds one model after another to the same array. One thread moves about 80,000 foxes in a second, so 1,000 foxes take 12 milliseconds of each frame. Use [threads](/guide/threads.html) for a crowd of that size.

## Files from Blender {#blender}

Choose "glTF 2.0" in Blender's export menu. The same works without opening Blender:

```sh
blender fox.blend --background --python-expr \
  "import bpy; bpy.ops.export_scene.gltf(filepath='fox.glb', export_format='GLB')"
```

## What is not read {#limits}

- Shapes that change by blending, such as faces that talk (morph targets).
- Files that need Draco, meshopt or KTX2 compression. They are refused, and the message names the extension.
- Cameras and lights in the file.

OBJ and STL files have a [reader in the examples](https://github.com/vyrn-lang/vyrn/tree/main/examples/model-files). It gives the same `Model`.

## A complete program {#program}

[Fox](https://github.com/vyrn-lang/vyrn/tree/main/examples/fox) is a fox to walk about with the arrow keys. It has shadows, and mixes three motions by its speed.
