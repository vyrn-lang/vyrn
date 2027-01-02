# std/html/diff

The edits that turn one view tree into another: what `std/web/dom` sends the browser after
an event. Only a client diffs, so a server that renders `std/html` does not hold this.

## OpSetText

```vyrn
type OpSetText = { path: Array<Int64>, text: String }
```

## OpSetAttrs

```vyrn
type OpSetAttrs = { path: Array<Int64>, old: Array<Attr>, new: Array<Attr> }
```

## OpReplace

```vyrn
type OpReplace = { path: Array<Int64>, html: Html }
```

## OpInsert

```vyrn
type OpInsert = { path: Array<Int64>, index: Int64, html: Html }
```

## OpRemove

```vyrn
type OpRemove = { path: Array<Int64>, index: Int64 }
```

## OpMove

```vyrn
type OpMove = { path: Array<Int64>, source: Int64, target: Int64 }
```

## PatchOp

```vyrn
type PatchOp = OpSetText | OpSetAttrs | OpReplace | OpInsert | OpRemove | OpMove
```

A DOM edit produced by `diff`, applied in order by `web/vyrn-dom.js`; the
wire form is `patchJson(diff(a, b))`. A path is a child-index vector from the
mount root (`[]` the root, `[2, 0]` the first child of its third child).
The host keeps the DOM node of each vnode at the vnode's index, and counts no node
that a browser extension or a script put between them.

`OpSetAttrs(path, old, new)` carries both attribute lists. The host writes only the
attributes that differ, so what the browser or the user put on
the element (typed text, a dialog's `open`) stays.

Each op's path is valid against the view as patched by every earlier op:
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

## patchJson

```vyrn
fn patchJson(ops: Array<PatchOp>) -> String
```

`ops` as the JSON that `web/vyrn-dom.js` applies.
