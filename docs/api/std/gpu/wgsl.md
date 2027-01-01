# std/gpu/wgsl

Kernels in WGSL, the language of a web page's GPU.

`wgsl` translates what `std/gpu` runs. A value has 32 bits there, so an integer of 64 is two
words, and an array of any element is an array of words. `web/vyrn-gpu.js` runs the module.

## wgsl

```vyrn
fn wgsl(code: CheckedCode) -> Translation
```

The module of WGSL that runs `code` once a lane, or no bytes if a program opens its GPU for
floats, which WGSL does not promise to round as the CPU does.
