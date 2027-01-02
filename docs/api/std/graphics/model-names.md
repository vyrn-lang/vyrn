# std/graphics/model-names

The names in a 3D model as types, so that a program which misspells one is not built.
`import { motion, joint } from modelNames("./fox.glb")` reads the file during the build.

## modelNames

```vyrn
fn modelNames(path: String) -> Code
```

Writes `motion(name)` and `joint(name)`, each the number of what the file at `path` calls so.
