# std/htmldiff

The edits that turn one view tree into another: what `std/dom` sends the browser after
an event. Only a client diffs, so a server that renders `std/html` does not hold this.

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

## patchJson

```vyrn
fn patchJson(ops: Array<PatchOp>) -> String
```

`ops` as the JSON that `web/vyrn-dom.js` applies.
