# fox

A fox to walk about: the up arrow walks, Shift runs, and the left and right arrows turn. It needs a GPU and SDL 3.

```sh
cd examples/fox
vyrn run main.vyrn
```

- [walk.vyrn](walk.vyrn) moves the fox and mixes its motions. Its names come from `fox.glb` during the build.
- [shaders.vyrn](shaders.vyrn) is what the GPU runs.
- [main.vyrn](main.vyrn) is the window, the keys and the camera.

## Credits

`fox.glb` is [Fox](https://github.com/KhronosGroup/glTF-Sample-Assets/tree/main/Models/Fox) from Khronos' sample models, unchanged:

- Model by PixelMannen, [CC0 1.0](https://creativecommons.org/publicdomain/zero/1.0/legalcode)
- Rigging and animation by tomkranis, [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/legalcode)
- Conversion to glTF by @AsoboStudio and @scurest, [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/legalcode)
