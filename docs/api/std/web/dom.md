# std/web/dom

The program's side of a mounted view: what `web/vyrn-dom.js` calls after each
event, and what an event's code may ask of the browser.

A client exports three functions, and a fourth when it has subscriptions:

```vyrn
import { fireEvent, mountedView, patchView, subscribeTo } from "std/web/dom"
import { subs, view } from "./app"

export extern fn vyrnPatch() -> String { return patchView(view()) }
export extern fn vyrnView() -> String { return mountedView() }
export extern fn vyrnEvent(event: String) -> Bool { return fireEvent(event) }
export extern fn vyrnSubs() -> String { return subscribeTo(subs()) }
```

The view last rendered stays here with its handlers, and an event finds them by the
place of its element in that view.

## Sub

```vyrn
type Sub = { name: String, handler: EventHandler }
```

What a view listens to beside its own elements, by the name the host knows it under.

## every

```vyrn
fn every(time: Duration, run: consume fn()) -> Sub
```

Runs `run` each time `time` has passed.

## keydown

```vyrn
fn keydown(key: String, run: consume fn(KeyEvent)) -> Sub
```

Runs `run` when `key`, a `KeyboardEvent.key`, goes down anywhere on the page.

## patchView

```vyrn
fn patchView(next: consume Html) -> String
```

Makes `next` the view and returns the ops that take the page to it, as JSON. A
component that `next` leaves out loses its state.

## holdView

```vyrn
fn holdView(next: consume Html) -> Unit
```

Makes `next` the view whose handlers [`fireEvent`](#fireevent) runs, for a program that shows it by
itself. A component that `next` leaves out loses its state.

## mountedView

```vyrn
fn mountedView() -> String
```

The whole view as JSON, for a page that builds it anew under another element.

## subscribeTo

```vyrn
fn subscribeTo(next: consume Array<Sub>) -> String
```

Makes `next` the subscriptions and returns what the host is to listen to, as JSON.

## stopEvent

```vyrn
fn stopEvent() -> Unit
```

Ends the climb of the event being handled: no handler of an element further out runs.
The other handlers of this element do.

## preventDefault

```vyrn
fn preventDefault() -> Unit
```

Keeps the browser from doing what it does on the event being handled, such as
following a link. A form is never sent by the browser, asked or not.

## fireEvent

```vyrn
fn fireEvent(report: String) -> Bool
```

Runs the handlers of the event `report` tells of, from its element outwards. Whether
the browser is to leave it at that.
