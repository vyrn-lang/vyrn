---
title: "Windows and drawing"
description: "Open a window on the desktop, react to the mouse and keys, and draw shapes and text."
group: "Other systems"
order: 4
---

## Open a window {#window}

This program shows a lamp. A click turns it on or off:

[window](../../guide/window.vyrn)

1. `Window.open("Lamp", 240, 160)` A title and a size. The window closes when `window` goes out of scope.
2. `windowEvents()` What happened since the last call. It waits until something does.
3. `if let Closed` The user closed the window.
4. `page.begin(` Starts a new picture in the size of the window.
5. `page.fill(` A box. Its corners have a radius of 40, and it is 80 wide, so it is a circle.
6. `page.paint(Cpu.threads())` Computes the pixels on all CPU threads.

`windowEvents(Duration.millis(16))` waits for at most 16 ms. Use this for a picture that moves.

The program needs SDL 3.4 or later on the machine where it runs. A build does not need it. If it is missing, `Window.open` returns the error `NoWindowLibrary`.

## React to input {#input}

| Event | Cause |
| --- | --- |
| `KeyDown` `KeyUp` | a key. `key` is its meaning, such as `"a"`, and `code` its place on the keyboard |
| `Typed` | text, also from an input method for Chinese or Japanese |
| `PointerMoved` `PointerDown` `PointerUp` | a mouse, a finger or a pen |
| `Scrolled` | a wheel or a touchpad |
| `FileDropped` | a file that was dropped on the window |
| `Resized` `Focused` `Themed` | a change of the window, or of light and dark |
| `PadPressed` `PadMoved` | a gamepad, after `useGamepads()` |

## Draw {#draw}

`std/graphics/draw` also works without a window. This program prints its picture as text:

[drawing](../../guide/drawing.vyrn)

1. `page.begin(16.0, 8.0, 1.0` 16 wide and 8 high, with one pixel for each unit.
2. `3.0)` The radius of the corners.
3. `pixels[y * page.wide + x]` The rows are stored one after another.

| Method | Draws |
| --- | --- |
| `fill` | a box |
| `outline` | the edge of a box |
| `shadow` | a soft shadow |
| `picture` | pixels of your own, stretched over an area |
| `clip` `unclip` | only inside an area |
| `text` | one line of text |

Sizes are in units. On a screen with a high resolution, `window.scale()` is 2 or more, and the same page is drawn with more pixels.

## Write text {#text}

Text needs a font, which comes from a file:

```vyrn
let Some(font) = Font.read(readFileBytes("inter.ttf") ?? []) else { return 1 }
let face = page.font(font)
page.text(face, "Hello", 20.0, 40.0, 16.0, Color.of(0xffffff))
```

The numbers are the left end of the line on which the letters stand, and the size. `text` returns the place where the text ends.

`std/graphics/font` draws no colour emoji, and does not join letters as Arabic needs.

## Draw with a GPU {#gpu}

`paint` takes any [device](/guide/gpu.html). This line uses a GPU if one exists, otherwise the CPU:

```vyrn
let device = Gpu.open() ?? Cpu.threads()
```

The pixels are the same on both.

[Desktop apps](/guide/desktop-apps.html) shows a component with text fields and buttons in a window, and [Draw in 3D](/guide/three-dimensions.html) draws triangles.
