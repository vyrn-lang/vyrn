# std/graphics/gltf-file

The parts of a glTF 2.0 file, for `std/graphics/gltf`: its JSON, and the numbers and pictures that it
names, from one `.glb` file or from a `.gltf` file with others beside it.

## Primitive

```vyrn
type Primitive = { attributes: Map<String, Int64>, indices: Option<Int64>, material: Option<Int64>, mode: Option<Int64> }
```

## Mesh

```vyrn
type Mesh = { primitives: Array<Primitive> }
```

## Node

```vyrn
type Node = { name: Option<String>, children: Option<Array<Int64>>, mesh: Option<Int64>, skin: Option<Int64>, matrix: Option<Array<Float32>>, translation: Option<Array<Float32>>, rotation: Option<Array<Float32>>, scale: Option<Array<Float32>> }
```

## Skin

```vyrn
type Skin = { inverseBindMatrices: Option<Int64>, joints: Array<Int64> }
```

## UsedTexture

```vyrn
type UsedTexture = { index: Int64, texCoord: Option<Int64> }
```

## Metal

```vyrn
type Metal = { baseColorFactor: Option<Array<Float32>>, baseColorTexture: Option<UsedTexture>, metallicFactor: Option<Float32>, roughnessFactor: Option<Float32>, metallicRoughnessTexture: Option<UsedTexture> }
```

## Material

```vyrn
type Material = { pbrMetallicRoughness: Option<Metal>, normalTexture: Option<UsedTexture>, occlusionTexture: Option<UsedTexture>, emissiveTexture: Option<UsedTexture>, emissiveFactor: Option<Array<Float32>>, alphaMode: Option<String>, alphaCutoff: Option<Float32>, doubleSided: Option<Bool> }
```

## Wrap

```vyrn
type Wrap = { wrapS: Option<Int64> }
```

How a picture goes on outside 0 to 1: 33071 is its edge, and any other number starts it again.

## Texture

```vyrn
type Texture = { source: Option<Int64>, sampler: Option<Int64> }
```

## Target

```vyrn
type Target = { node: Option<Int64>, path: String }
```

## Channel

```vyrn
type Channel = { sampler: Int64, target: Target }
```

## Sampler

```vyrn
type Sampler = { input: Int64, output: Int64, interpolation: Option<String> }
```

## Animation

```vyrn
type Animation = { name: Option<String>, channels: Array<Channel>, samplers: Array<Sampler> }
```

## Gltf

```vyrn
type Gltf = { buffers: Option<Array<Buffer>>, bufferViews: Option<Array<BufferView>>, accessors: Option<Array<Accessor>>, images: Option<Array<Picture>>, scene: Option<Int64>, scenes: Option<Array<Scene>>, extensionsRequired: Option<Array<String>>, meshes: Option<Array<Mesh>>, nodes: Option<Array<Node>>, skins: Option<Array<Skin>>, materials: Option<Array<Material>>, textures: Option<Array<Texture>>, samplers: Option<Array<Wrap>>, animations: Option<Array<Animation>> }
```

The JSON of a file.

## GltfFile

```vyrn
type GltfFile = { json: Gltf, bytes: Array<UInt8>, starts: Array<Int64>, lengths: Array<Int64>, room: Int64 }
```

A file with the bytes of all its buffers in one array. Buffer `i` starts at `starts[i]` and has
`lengths[i]` bytes, which `bytes` holds. `room` is the memory that the model may still take.

## Numbers

```vyrn
type Numbers = { at: Int64, count: Int64, wide: Int64, stride: Int64, form: Int64, shares: Bool }
```

Numbers in `bytes`: `wide` in each of `count` items, which lie `stride` bytes apart. The last
one ends inside `bytes`. `shares` is whether whole numbers stand for parts of 1.

## item

```vyrn
fn item<T>(list: Option<Array<T>>, i: Int64, place: String) -> Result<T, ModelRefused>
```

The item `i` of the list that the file calls `place`.

## gltfJson

```vyrn
fn gltfJson(bytes: Array<UInt8>) -> Result<Gltf, ModelRefused>
```

The JSON of a file alone, without the bytes it names.

## opened

```vyrn
fn opened(file: consume Array<UInt8>, beside: fn(String) -> Option<Array<UInt8>>, most: Int64) -> Result<GltfFile, ModelRefused>
```

Opens a file and the ones it names, which `beside` reads, for a model of at most `most` bytes.

## GltfFile.take

```vyrn
fn GltfFile.take(modify self: GltfFile, n: Int64, place: String) -> Result<Bool, ModelRefused>
```

Counts `n` bytes that the model is about to take. A file can name one list again and again, so its
own size says nothing about the model's.

## GltfFile.part

```vyrn
fn GltfFile.part(self: GltfFile, i: Int64) -> Result<Part, ModelRefused>
```

## GltfFile.row

```vyrn
fn GltfFile.row(modify self: GltfFile, i: Int64, wide: Int64, role: String) -> Result<Numbers, ModelRefused>
```

The items of an accessor, each of `wide` numbers, for what the file calls `role`.

## GltfFile.zeros

```vyrn
fn GltfFile.zeros(modify self: GltfFile, r: Numbers, place: String) -> Result<Numbers, ModelRefused>
```

A row of zeros, which an accessor without bytes stands for.

## GltfFile.changed

```vyrn
fn GltfFile.changed(modify self: GltfFile, r: Numbers, s: Sparse, place: String) -> Result<Numbers, ModelRefused>
```

A copy of `r` in which the items that `s` names are replaced.

## GltfFile.firstNodes

```vyrn
fn GltfFile.firstNodes(self: GltfFile) -> Option<Array<Int64>>
```

The nodes that the file's scene starts from. `None` for every node that no other one carries.

## GltfFile.pictures

```vyrn
fn GltfFile.pictures(modify self: GltfFile, beside: fn(String) -> Option<Array<UInt8>>) -> Result<Array<Array<UInt8>>, ModelRefused>
```

The pictures' files, in the order of the numbers that a texture names.

## numberAt

```vyrn
fn numberAt(bytes: Array<UInt8>, r: Numbers, i: Int64, k: Int64) -> Float32
```

The number `k` of the item `i`.

## wholeAt

```vyrn
fn wholeAt(bytes: Array<UInt8>, r: Numbers, i: Int64, k: Int64) -> Int64
```

The number `k` of the item `i` as a whole one, or -1 if it is not stored as one.
