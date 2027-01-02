# model-files

Reads OBJ and STL files as the `Model` that std's glTF reader gives, so the code that draws a model stays the same.

```sh
cd examples/model-files
vyrn run main.vyrn box.obj
```

```
box.obj: 12 triangles, 36 corners
  2.0 by 1.0 by 3.0 meters
  materials: 3, pictures: 0
```

A program imports only the reader it needs:

```vyrn
import { readStl } from "github:vyrn-lang/vyrn@main/examples/model-files/stl.vyrn"
```

- [obj.vyrn](obj.vyrn) reads the shape, and the colors, pictures and transparency from the MTL file beside it.
- [stl.vyrn](stl.vyrn) reads the binary and the written form. STL has no colors and no unit, so `readStl` takes the size of one unit and expects millimeters.

If you can choose the format, choose [glTF](../../std/graphics/gltf.vyrn). OBJ and STL hold no motions. Both readers need the whole file in memory.
