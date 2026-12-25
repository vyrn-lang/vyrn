# std/html

The view tree and its string renderer. A view is a pure function
returning `Html`; the server renders it with `toHtmlString`, and in a browser
`std/dom` sends the `diff` of two to `web/vyrn-dom.js`, which patches the DOM.

  import { el, text, cls, attr, on, keyed, empty, toHtmlString, document } from "std/html"

## Attr

```vyrn
type Attr = enum { Cls(String), Id(String), A(String, String), On(String, EventHandler), Key(String) }
```

An attribute on an element. `On(event, handler)` runs `handler` on the DOM event
`event`; it stays in the tree, so markup shows nothing of it. `Key(k)` is list
identity for the keyed differ and renders as `data-key="k"`.

## Markup

```vyrn
type Markup = enum { TrustedMarkup(String) }
```

Markup the program vouches for. `Raw` and `v-html` take only this, so no
`String` reaches the page unescaped. `toMarkup` renders a tree, and
`toMarkup(text(s))` escapes a string. `TrustedMarkup(s)` is the escape
hatch: write it only for markup the program owns, never for text from input.
`fromJson` also builds one, so decode a `Markup` only from the program's own
output.

## Html

```vyrn
type Html = enum { Empty, Text(String), Raw(Markup), El(String, Array<Attr>, Array<Html>) }
```

A node in the view tree. `Text` is always escaped; `Raw` is never escaped.
`Empty` renders as nothing.

## copyHtmlArray

```vyrn
fn copyHtmlArray(ks: Array<Html>) -> Array<Html>
```

Exported because `ks.copy()` cannot be written for this element type: a
declared `Copy` answers for the whole value, not a part of one.

## el

```vyrn
fn el(tag: consume String, attrs: consume Array<Attr>, kids: consume Array<Html>) -> Html
```

## text

```vyrn
fn text(s: consume String) -> Html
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

## on

```vyrn
fn on(event: consume String, handler: consume EventHandler) -> Attr
```

## keyed

```vyrn
fn keyed(k: consume String, node: consume Html) -> Html
```

Keying a non-element node returns it unchanged.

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

## PatchOp

```vyrn
type PatchOp = enum { OpSetText(Array<Int64>, String), OpSetAttrs(Array<Int64>, Array<Attr>, Array<Attr>), OpReplace(Array<Int64>, Html), OpInsert(Array<Int64>, Int64, Html), OpRemove(Array<Int64>, Int64), OpMove(Array<Int64>, Int64, Int64) }
```

A DOM edit produced by `diff`, applied in order by `web/vyrn-dom.js`; the
wire form is `patchJson(diff(a, b))`. A path is a child-index vector from the
mount root (`[]` the root, `[2, 0]` the first child of its third child).
Each vnode maps to one DOM node, so a vnode index is a `childNodes` index.

`OpSetAttrs(path, old, new)` carries both attribute lists. The host writes
where they differ and nowhere else, so what the browser or the user put on
the element (typed text, a dialog's `open`) stays.

Each op's path is valid against the DOM as patched by every earlier op:
  - A kind or tag change is one `OpReplace`.
  - An element's children come before its own `OpSetAttrs`, because a
    `<select>` takes its value from the options it holds.
  - Children pair up by key, or by having none: from the front while the
    two lists agree, then from the back, then the nth child of a key left
    in the middle with the nth of that key. `OpRemove` drops the unpaired
    old children high to low; then, left to right, `OpInsert` adds the
    unpaired new ones and `OpMove` moves the fewest paired ones that give
    the new order. Each pair is diffed last, at its final index.

## diff

```vyrn
fn diff(old: Html, new: Html) -> Array<PatchOp>
```

Applying the ops in order turns a DOM built from `old` into one built from `new`.

## htmlJson

```vyrn
fn htmlJson(h: Html) -> String
```

`h` as the JSON that `web/vyrn-dom.js` builds.

## patchJson

```vyrn
fn patchJson(ops: Array<PatchOp>) -> String
```

`ops` as the JSON that `web/vyrn-dom.js` applies.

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
