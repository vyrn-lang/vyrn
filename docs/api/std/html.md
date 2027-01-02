# std/html

The view tree and its string renderer. A view is a pure function
returning `Html`; the server renders it with `toHtmlString`, and in a browser
`std/web/dom` sends the `diff` (`std/html/diff`) of two to `web/vyrn-dom.js`, which patches the DOM.

```vyrn
import { cls, el, text, toHtmlString } from "std/html"

fn greeting(name: String) -> String {
    return toHtmlString(el("p", [cls("lead")], [text("Hello, \{name}")]))
}
```

## EventHandler

```vyrn
type EventHandler = { run: fn(Array<String>) }
```

A handler: `run` takes the parts of the host's report of an event and reads from them
the fields its kind has. `std/html/events` makes one for each kind, so a program holds the
reader of a kind only when a view of it handles that kind.

## Cls

```vyrn
type Cls = { value: String }
```

## Id

```vyrn
type Id = { value: String }
```

## A

```vyrn
type A = { name: String, value: String }
```

## On

```vyrn
type On = { event: String, handler: EventHandler }
```

## Key

```vyrn
type Key = { value: String }
```

## Attr

```vyrn
type Attr = Cls | Id | A | On | Key
```

An attribute on an element. `On(event, handler)` runs `handler` on the DOM event
`event`; it stays in the tree, so markup shows nothing of it. `Key(k)` is list
identity for the keyed differ and renders as `data-key="k"`.

## TrustedMarkup

```vyrn
type TrustedMarkup = { value: String }
```

## Markup

```vyrn
type Markup = TrustedMarkup
```

Markup the program vouches for. `Raw` and `v-html` take only this, so no
`String` reaches the page unescaped. `toMarkup` renders a tree, and
`toMarkup(text(s))` escapes a string. `TrustedMarkup(s)` is the escape
hatch: write it only for markup the program owns, never for text from input.
`fromJson` also builds one, so decode a `Markup` only from the program's own
output.

## Empty

```vyrn
type Empty = {  }
```

## Text

```vyrn
type Text = { value: String }
```

## Raw

```vyrn
type Raw = { value: Markup }
```

## El

```vyrn
type El = { tag: String, attrs: Array<Attr>, kids: Array<Html> }
```

## Html

```vyrn
type Html = Empty | Text | Raw | El
```

A node in the view tree. `Text` is always escaped; `Raw` is never escaped.
`Empty` renders as nothing.

## el

```vyrn
fn el(tag: consume String, attrs: consume Array<Attr>, kids: consume Array<Html>) -> Html
```

## text

```vyrn
fn text(s: consume String) -> Html
```

A text node. It is escaped in each element, `script` and `style` too, where a browser
does not undo the escape: `a < b` arrives there as `a &lt; b`. Write code of the program as
`Raw(TrustedMarkup(code))`, and a value that a script reads as JSON without a `<`, which
could end the element:

```vyrn
import { Html, Raw, TrustedMarkup, attr, el } from "std/html"

fn data(names: Array<String>) -> Html {
    let json = toJson(names).replace("<", "\\u003C")
    return el("script", [attr("type", "application/json")], [Raw(TrustedMarkup(json))])
}
```

## empty

```vyrn
fn empty() -> Html
```

## cls

```vyrn
fn cls(s: consume String) -> Attr
```

## attr

```vyrn
fn attr(n: consume String, v: consume String) -> Attr
```

An attribute. Its value is escaped and cannot leave its quotes, but the browser still
acts on it: an address may be `javascript:..`, `srcdoc` holds a page, and `style` and `onclick`
hold code. Keep text from input out of the last three, and give an address from input a
type that names its schemes:

```vyrn
import { Html, attr, el, text } from "std/html"

type WebUrl = String where value =~ "https?://.+"

fn link(to: WebUrl) -> Html {
    return el("a", [attr("href", to.copy())], [text(to.copy())])
}
```

## on

```vyrn
fn on(event: consume String, handler: consume EventHandler) -> Attr
```

## keyed

```vyrn
fn keyed(k: consume String, node: consume Html) -> Html
```

`node` with the key `k`, in the place of one it has. A non-element node returns unchanged.

## toHtmlString

```vyrn
fn toHtmlString(h: Html) -> String
```

Renders a view tree to HTML. Text and attribute values are escaped; `Raw`
is not.

# Panics

On a tag or attribute name outside `[A-Za-z0-9_:-]`, or children on
a void element.

## toMarkup

```vyrn
fn toMarkup(h: Html) -> Markup
```

Renders a view tree as `Markup`. Its `Text` is escaped here, once, and a
`Raw` holding the result is never escaped again.

## markupString

```vyrn
fn markupString(m: Markup) -> String
```

The markup as written, for a reader such as a search index.

## document

```vyrn
fn document(title: String, root: Array<Attr>, head: Array<Html>, body: Html) -> String
```

A full `<!doctype html>` page. `title` is escaped, and `root` holds the
attributes of the `html` element.

## withAttr

```vyrn
fn withAttr(node: consume Html, a: consume Attr) -> Html
```

`node` with `a` after its attributes. A non-element node returns unchanged.
