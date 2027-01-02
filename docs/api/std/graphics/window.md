# std/graphics/window

Windows of the desktop, and what a person does in them.

```vyrn
import { print } from "std/io"
import { Area, Canvas, Color } from "std/graphics/draw"
import { Cpu } from "std/gpu/kernels"
import { Closed, PointerDown, Window, windowEvents } from "std/graphics/window"

fn main() -> Int64 {
    let Ok(window) = Window.open("Hello", 320, 200) else {
        print("no window")
        return 1
    }
    let mut page = Canvas.of()
    let mut on = false
    let mut open = true
    while open {
        for event in windowEvents() {
            if let Closed = event.what { open = false }
            if let PointerDown(_, _, _) = event.what { on = !on }
        }
        let (wide, high) = window.size()
        page.begin(wide, high, window.scale(), Color.of(0xf3f4f8))
        let ink = Color.of(if on { 0x4f46e5 } else { 0xdfe2ea })
        page.fill(Area { x: 20.0, y: 20.0, wide: 80.0, high: 40.0 }, ink, 20.0)
        window.show(page.paint(Cpu.threads()), page.wide)
    }
    return 0
}
```

A window shows an array of pixels, which `std/graphics/draw` makes of boxes and text. Each other length
and place is in units, the same size to the eye on every screen, and `window.scale()` is how
many pixels a unit takes.

The windows are SDL's, version 3.4 or later, which a program finds beside itself or among the
system's libraries when it opens its first window. A native program and `vyrn run` open
windows, a page and a wasm module do not.

## NoWindowLibrary

```vyrn
type NoWindowLibrary = {  }
```

The machine has no SDL 3.

## NoScreen

```vyrn
type NoScreen = { why: String }
```

The machine has no screen the program may use, and why.

## WindowRefused

```vyrn
type WindowRefused = { why: String }
```

The system refused the window, and why.

## WindowError

```vyrn
type WindowError = NoWindowLibrary | NoScreen | WindowRefused
```

## Window

```vyrn
type Window = { at: Int64 }
```

A window. Its release closes it.

## Closed

```vyrn
type Closed = {  }
```

The user asks to close the window, or to end the program. The window stays until the program
releases it.

## Resized

```vyrn
type Resized = { wide: Float64, high: Float64, scale: Float64 }
```

The window has a new size or scale, or its first.

## Focused

```vyrn
type Focused = { on: Bool }
```

The window's keys go to this program from now on, or no longer.

## Themed

```vyrn
type Themed = { dark: Bool }
```

The user turned the system dark or light.

## Modifiers

```vyrn
type Modifiers = { shift: Bool, control: Bool, alt: Bool, system: Bool }
```

The keys that change what others do. `system` is the Windows key, or Command on a Mac.

## KeyPlace

```vyrn
type KeyPlace = String where value =~ "Key[A-Z]|Digit[0-9]|F([1-9]|1[0-9]|2[0-4])|Arrow(Left|Right|Up|Down)|(Control|Shift|Alt|Meta)(Left|Right)|Enter|Escape|Backspace|Tab|Space|Minus|Equal|Bracket(Left|Right)|Backslash|Semicolon|Quote|Backquote|Comma|Period|Slash|CapsLock|PrintScreen|ScrollLock|Pause|Insert|Home|PageUp|Delete|End|PageDown|NumLock|Numpad([0-9]|Divide|Multiply|Subtract|Add|Enter|Decimal|Equal)|IntlBackslash|ContextMenu|Power|Unidentified"
```

The place of a key, by what a US keyboard has there. These are the names of `KeyboardEvent.code`,
and `"Unidentified"` is any other key. A comparison with a name that is not here does not compile.

## KeyDown

```vyrn
type KeyDown = { key: String, code: KeyPlace, with: Modifiers, again: Bool }
```

A key went down. `key` is what it means to this user, `"a"`, `"?"` or `"ArrowLeft"`, and `code` is
its place. `again` is true for a key that is held.

## KeyUp

```vyrn
type KeyUp = { key: String, code: KeyPlace, with: Modifiers }
```

A key went up.

## Typed

```vyrn
type Typed = { text: String }
```

The user wrote `text`, by keys or an input method.

## Composing

```vyrn
type Composing = { text: String }
```

An input method composes `text`, which is not written yet: the program shows it where the
caret is. An empty one ends it.

## Mouse

```vyrn
type Mouse = {  }
```

## Finger

```vyrn
type Finger = {  }
```

## Pen

```vyrn
type Pen = {  }
```

## PointerKind

```vyrn
type PointerKind = Mouse | Finger | Pen
```

What points at the window.

## Pointer

```vyrn
type Pointer = { kind: PointerKind, id: Int64, x: Float64, y: Float64, pressure: Float64 }
```

A mouse, a finger or a pen at a place. Each finger has an `id` of its own while it is down.
`pressure` is 0 to 1, and 0.5 for a pressed button.

## PointerMoved

```vyrn
type PointerMoved = { pointer: Pointer }
```

## PointerDown

```vyrn
type PointerDown = { pointer: Pointer, button: Int64, clicks: Int64 }
```

`button` is 1 for the left one, 2 for the middle and 3 for the right. `clicks` is 2 for the
second press of a double click.

## PointerUp

```vyrn
type PointerUp = { pointer: Pointer, button: Int64, clicks: Int64 }
```

## PointerLeft

```vyrn
type PointerLeft = { pointer: Pointer }
```

The pointer left the window, or the system took the touch away.

## Scrolled

```vyrn
type Scrolled = { x: Float64, y: Float64, right: Float64, down: Float64 }
```

The user scrolled at a place by lines to the right and down. A touchpad gives parts of a line.

## FileDropped

```vyrn
type FileDropped = { path: String, x: Float64, y: Float64 }
```

The user dropped the file of `path` on the window. A folder is one too.

## TextDropped

```vyrn
type TextDropped = { text: String, x: Float64, y: Float64 }
```

## PadAdded

```vyrn
type PadAdded = { pad: Int64, name: String }
```

A gamepad was connected. `pad` is its number in every event of it.

## PadRemoved

```vyrn
type PadRemoved = { pad: Int64 }
```

## PadButton

```vyrn
type PadButton = String where value =~ "south|east|west|north|back|guide|start|(left|right)-(stick|shoulder)|up|down|left|right|share|(left|right)-paddle-[12]|touchpad|other"
```

A button of a gamepad, by its place on a pad of any maker. The four on the right are `"south"`,
`"east"`, `"west"` and `"north"`, which are A, B, X and Y of an Xbox pad.

## PadAxis

```vyrn
type PadAxis = String where value =~ "(left|right)-[xy]|(left|right)-trigger|other"
```

A direction of a stick, or a trigger.

## PadPressed

```vyrn
type PadPressed = { pad: Int64, button: PadButton, down: Bool }
```

A button went down or up.

## PadMoved

```vyrn
type PadMoved = { pad: Int64, axis: PadAxis, to: Float64 }
```

A stick or a trigger moved. `to` is -1 for left and up and 1 for right and down, and 0 to 1 for a
trigger.

## PadTouched

```vyrn
type PadTouched = { pad: Int64, finger: Int64, down: Bool, x: Float64, y: Float64, pressure: Float64 }
```

A finger on the touchpad of a gamepad, at parts of its width and height.

## PadTurned

```vyrn
type PadTurned = { pad: Int64, x: Float64, y: Float64, z: Float64 }
```

How a gamepad turns, in radians a second around its three axes.

## PadPushed

```vyrn
type PadPushed = { pad: Int64, x: Float64, y: Float64, z: Float64 }
```

What pushes a gamepad along its three axes, in meters a second squared, gravity included.

## FilesChosen

```vyrn
type FilesChosen = { paths: Array<String> }
```

The answer to `askFiles`, `askSave` or `askFolder`: an empty list if the user cancelled.

## NoFileDialog

```vyrn
type NoFileDialog = {  }
```

The system could show no dialog for files.

## TrayChosen

```vyrn
type TrayChosen = { entry: Int64, on: Bool }
```

The user chose the entry at place `entry` of the tray's menu. `on` is whether it is checked now.

## WindowInput

```vyrn
type WindowInput = Closed | Resized | Focused | Themed | KeyDown | KeyUp | Typed | Composing | PointerMoved | PointerDown | PointerUp | PointerLeft | Scrolled | FileDropped | TextDropped | PadAdded | PadRemoved | PadPressed | PadMoved | PadTouched | PadTurned | PadPushed | FilesChosen | NoFileDialog | TrayChosen
```

## WindowEvent

```vyrn
type WindowEvent = { window: Int64, what: WindowInput }
```

What happened, and in which window: its `id()`, or 0 for the whole program.

## FileKind

```vyrn
type FileKind = { name: String, endings: Array<String> }
```

What a dialog for files lists: a name for the user and the endings of such files, as in
`FileKind { name: "Pictures", endings: ["png", "jpg"] }`. The ending `"*"` is every file.

## TrayEntry

```vyrn
type TrayEntry = { label: String, checked: Option<Bool>, enabled: Bool }
```

An entry of the tray's menu. `checked` is `None` for one that is never checked. An empty
`label` is a rule between entries.

## Window.open

```vyrn
fn Window.open(title: String, wide: Int64 where value > 0, high: Int64 where value > 0, resizable: Bool = true) -> Result<Window, WindowError>
```

A window titled `title`, whose inside is `wide` by `high` units. The window appears with its first picture.

## Window.id

```vyrn
fn Window.id(self: Window) -> Int64
```

The number the window's events have.

## Window.size

```vyrn
fn Window.size(self: Window) -> (Float64, Float64)
```

How many units its inside is wide and high.

## Window.scale

```vyrn
fn Window.scale(self: Window) -> Float64
```

How many pixels a unit takes on the screen the window is on: 1, or 1.5 or 2 on a dense one.

## Window.show

```vyrn
fn Window.show(self: Window, pixels: Array<UInt32>, wide: Int64 where value > 0) -> Bool
```

Shows `pixels`, each `0xRRGGBB`, in rows of `wide`. The picture stays until the next. It
is stretched if the window has another size. This waits for the screen, so a program that
draws without a pause draws once for each picture the screen shows.

## Window.setTitle

```vyrn
fn Window.setTitle(self: Window, title: String) -> Bool
```

## Window.setFullScreen

```vyrn
fn Window.setFullScreen(self: Window, on: Bool) -> Bool
```

Gives the window the whole screen, or takes it back.

## Window.setIcon

```vyrn
fn Window.setIcon(self: Window, pixels: Array<UInt32>, wide: Int64 where value > 0) -> Bool
```

The window's icon: pixels of `0xAARRGGBB`, in rows of `wide`.

## Window.setTyping

```vyrn
fn Window.setTyping(self: Window, on: Bool) -> Bool
```

Whether keys write text, as they do at first. A game turns it off, so that an input
method leaves its keys alone.

## Window.setCaret

```vyrn
fn Window.setCaret(self: Window, x: Float64, y: Float64, wide: Float64, high: Float64) -> Bool
```

Says where the caret is, so that an input method opens its list beside it.

## Window.askFiles

```vyrn
fn Window.askFiles(self: Window, kinds: Array<FileKind>, many: Bool = false, from: String = "") -> Bool
```

Asks the user for a file to open, or for several with `many`. The program goes on, and
the answer is the event `FilesChosen` of this window. `kinds` may be empty, and `from` is a
path the dialog begins at.

## Window.askSave

```vyrn
fn Window.askSave(self: Window, kinds: Array<FileKind>, from: String = "") -> Bool
```

Asks the user where to save a file. `from` may name it.

## Window.askFolder

```vyrn
fn Window.askFolder(self: Window, from: String = "") -> Bool
```

Asks the user for a folder.

## Tray

```vyrn
type Tray = { number: Int64 }
```

The program's icon in the system's tray. It is there for as long as this value is: keep it in a name.
A program has one, so a new one takes the place of the one before.

## Tray.open

```vyrn
fn Tray.open(pixels: Array<UInt32>, wide: Int64 where value > 0, tip: String, entries: Array<TrayEntry>) -> Result<Tray, WindowError>
```

Shows an icon of `0xAARRGGBB` pixels in rows of `wide`, with `tip` for a pointer that rests on
it and a menu of `entries`. On Linux it needs GTK 3 and the library of app indicators.

## Tray.setEntries

```vyrn
fn Tray.setEntries(self: Tray, entries: Array<TrayEntry>) -> Bool
```

Gives the menu other entries. False if a newer icon took the place of this one.

## useGamepads

```vyrn
fn useGamepads() -> Bool
```

Adds gamepads to `windowEvents` from here on, first a `PadAdded` for each connected one.

## rumble

```vyrn
fn rumble(pad: Int64, heavy: Float64, light: Float64, time: Duration) -> Bool
```

Shakes gamepad `pad` for `time` with its heavy and its light motor, each 0 to 1.

## setMotion

```vyrn
fn setMotion(pad: Int64, on: Bool) -> Bool
```

Turns the events `PadTurned` and `PadPushed` of gamepad `pad` on or off. It is false for a pad
without motion sensors.

## windowEvents

```vyrn
fn windowEvents(within: Duration = days(..)) -> Array<WindowEvent>
```

What happened in the program's windows since the last call. If nothing did, it waits for up
to `within`, and without one until something does. Of moves and sizes that follow each other
only the last is kept.

## PointerShape

```vyrn
type PointerShape = String where value =~ "default|text|wait|crosshair|progress|nwse-resize|nesw-resize|ew-resize|ns-resize|move|not-allowed|pointer"
```

The shape of a pointer, by its name in CSS.

## setPointerShape

```vyrn
fn setPointerShape(shape: PointerShape) -> Bool
```

Gives the pointer the shape `shape`.

## isDark

```vyrn
fn isDark() -> Bool
```

Whether the user's system is dark.

## copyText

```vyrn
fn copyText(text: String) -> Bool
```

Puts `text` on the clipboard.

## pastedText

```vyrn
fn pastedText() -> String
```

The text on the clipboard, empty if it holds none.
