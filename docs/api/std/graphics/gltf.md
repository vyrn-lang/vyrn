# std/graphics/gltf

Reads 3D models from glTF 2.0 files, the open standard for finished models: their triangles, materials
and pictures, the limbs that carry them and their motions.

`openModel(path)` reads a `.glb` file, in which everything lies, or a `.gltf` file with the files that it
names. `readGlb` and `readGltf` take bytes instead, from a package or the web. Blender and most other
programs for 3D models write both kinds.

Left out are lights, cameras, colors at corners, faces that change shape without bones, and
pictures placed by a second set of places. A file that says it cannot be shown without an extension,
such as Draco's compression, is refused with the extension's name.

## gltfNames

```vyrn
fn gltfNames(bytes: Array<UInt8>) -> Result<(Array<String>, Array<String>), ModelRefused>
```

The names of the motions and of the limbs of a file, in the order that its `Model` has them. Only the
JSON is read.

## readGlb

```vyrn
fn readGlb(bytes: consume Array<UInt8>, most: Int64 = 1073741824) -> Result<Model, ModelRefused>
```

Reads the model of a file that holds everything, such as a `.glb` file. The model takes at most about
`most` bytes of memory. A small file can describe a huge model, so choose `most` for files from outside.

## readGltf

```vyrn
fn readGltf(bytes: consume Array<UInt8>, beside: fn(String) -> Option<Array<UInt8>>, most: Int64 = 1073741824) -> Result<Model, ModelRefused>
```

Reads the model of a `.gltf` or a `.glb` file. `beside` gives the bytes of a file that it names, by
a path from the folder of this one, such as `fox.bin` or `pictures/fur.png`. With the files in a
`Map`, it is `readGltf(bytes, name -> files[name].copy())`. `most` is as in `readGlb`.

## openModel

```vyrn
fn openModel(path: String, most: Int64 = 1073741824) -> Result<Model, ModelRefused>
```

Reads the model in the `.glb` or `.gltf` file at `path`, and the files that it names from its folder.
`most` is as in `readGlb`.
