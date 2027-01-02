# std/html/attributes

What a bound `.vyx` attribute may hold, and how it lands on an element.

`std/vyx` writes a call of this module for each `:name="expr"`. The type of the
expression decides: a `String` is the text, an `Int64` or `Bool` is its own text,
and an `Option` leaves the attribute out when it is `None`. A type of your own
joins in with one member:

```vyrn
import { AttrText } from "std/html/attributes"

type Start = {}
type End = {}
type Side = Start | End

impl AttrText for Side {
    fn attrText(self) -> Option<String> {
        return Some(match self {
            Start => "start",
            End => "end",
        })
    }
}
```

An attribute that HTML reads by its presence, such as `disabled`, takes a `Bool`
only, because `disabled="false"` disables.

## AttrText

```vyrn
protocol AttrText { fn attrText(self) -> Option<String> }
```

A value an attribute can hold. `None` leaves the attribute out.

## bindAttr

```vyrn
fn bindAttr<T: AttrText>(out: modify Array<Attr>, name: consume String, value: T) -> Unit
```

Adds `name` with the text of `value` to `out`, or nothing if it has no text.

## bindFlag

```vyrn
fn bindFlag(out: modify Array<Attr>, name: consume String, on: Bool) -> Unit
```

Adds the bare attribute `name` to `out` when `on`.

## adorn

```vyrn
fn adorn(node: consume Html, extra: consume Array<Attr>) -> Html
```

`node` with the attributes a component's caller wrote on its tag. Classes join the
node's own, an event is added, and any other attribute replaces the node's of that
name. A node that is not an element returns unchanged.

## hole

```vyrn
fn hole() -> Html
```

The place in a tree that [`withText`](#withtext) fills: an element without a name, which no
template writes.

## withText

```vyrn
fn withText(node: Html, text: Array<Html>) -> Html
```

`node` with a copy of `text` in the place of each [`hole`](#hole) it holds.
