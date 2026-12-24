# std/event

What a DOM event hands its handler, and the handler as a view holds it.

`std/vyx` writes a [`EventHandler`](#eventhandler) for each `@event="code"`, and the code reads the
event as `event`. `std/htmlspec.json` says which kind each event name has, and this
module has a constructor of a handler for each kind: `click` is a `Mouse` event, so [`onMouse`](#onmouse)
makes the handler and `event` is a [`MouseEvent`](#mouseevent). A `Plain` event carries nothing, and its
code has no `event`.

```vyrn
import { KeyEvent } from "std/event"

fn search(e: KeyEvent, query: String) {
    if e.key == "Enter" {
        run(query)
    }
}
```

`std/dom` runs the handlers in a browser. This module holds no state, so a server
that renders the same view stays free of it.

## MouseEvent

```vyrn
type MouseEvent = { button: Int64, clientX: Int64, clientY: Int64, altKey: Bool, ctrlKey: Bool, metaKey: Bool, shiftKey: Bool }
```

A click, or anything else a pointer does. `button` is 0 for the main one, and the
position is in whole CSS pixels of the viewport.

## WheelEvent

```vyrn
type WheelEvent = { deltaX: Int64, deltaY: Int64, altKey: Bool, ctrlKey: Bool, metaKey: Bool, shiftKey: Bool }
```

A turn of the wheel, in whole units of what the browser reports, pixels as a rule.

## KeyEvent

```vyrn
type KeyEvent = { key: String, code: String, repeat: Bool, altKey: Bool, ctrlKey: Bool, metaKey: Bool, shiftKey: Bool }
```

A key: `key` is what it types or its name (`"a"`, `"Enter"`), `code` its place on
the keyboard, and `repeat` is true while it is held.

## InputEvent

```vyrn
type InputEvent = { value: String, checked: Bool }
```

What a form control holds now. `checked` is a checkbox's or a radio button's.

## FormField

```vyrn
type FormField = { name: String, value: String }
```

One control of a sent form.

## SubmitEvent

```vyrn
type SubmitEvent = { fields: Array<FormField> }
```

The controls a form sends, in order. A file is left out.

## ToggleEvent

```vyrn
type ToggleEvent = { open: Bool }
```

Whether a `<details>`, a `<dialog>` or a popover is open now.

## EventHandler

```vyrn
type EventHandler = enum { OnEvent(fn()), OnMouse(fn(MouseEvent)), OnWheel(fn(WheelEvent)), OnKey(fn(KeyEvent)), OnInput(fn(InputEvent)), OnSubmit(fn(SubmitEvent)), OnToggle(fn(ToggleEvent)) }
```

A handler, by the kind of the event it takes.

## onPlain

```vyrn
fn onPlain(run: consume fn()) -> EventHandler
```

A handler of an event that carries nothing.

## onMouse

```vyrn
fn onMouse(run: consume fn(MouseEvent)) -> EventHandler
```

A handler of a pointer's event.

## onWheel

```vyrn
fn onWheel(run: consume fn(WheelEvent)) -> EventHandler
```

A handler of `wheel`.

## onKey

```vyrn
fn onKey(run: consume fn(KeyEvent)) -> EventHandler
```

A handler of a key's event.

## onInput

```vyrn
fn onInput(run: consume fn(InputEvent)) -> EventHandler
```

A handler of `input` and `change`.

## onSubmit

```vyrn
fn onSubmit(run: consume fn(SubmitEvent)) -> EventHandler
```

A handler of `submit`.

## onToggle

```vyrn
fn onToggle(run: consume fn(ToggleEvent)) -> EventHandler
```

A handler of `toggle` and `beforetoggle`.

## EventData

```vyrn
type EventData = { button: Int64, clientX: Int64, clientY: Int64, deltaX: Int64, deltaY: Int64, key: String, code: String, repeat: Bool, altKey: Bool, ctrlKey: Bool, metaKey: Bool, shiftKey: Bool, value: String, checked: Bool, open: Bool, fields: Array<FormField> }
```

What the host reports of any event. A field the event has not holds zero, `false`
or `""`.

## fieldOf

```vyrn
fn fieldOf(e: SubmitEvent, name: String) -> Option<String>
```

The value the form control `name` sends, or `None` when the form sends none.

## runHandler

```vyrn
fn runHandler(h: EventHandler, data: EventData) -> Unit
```

Runs `h` with what its kind takes of `data`.

## keyOf

```vyrn
fn keyOf(data: EventData) -> KeyEvent
```

The key `data` reports.
