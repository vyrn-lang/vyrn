# std/vyx

The `.vyx` single-file component compiler, in comptime-pure Vyrn.

`components(dir)` reads every `<Name>.vyx` in `dir` at compile time and
synthesizes one module that exports one pure view function per component,
built from `std/html` calls. `std/ui`'s `pages` compiles `.vyx` pages,
layouts and error pages through `vyxPage`, `vyxLayout` and `vyxError`.
[`vyxParseTemplate`](#vyxparsetemplate) gives a generator or a tool the parsed `<template>`.

  import { components } from "std/vyx"
  import { itemRow, cart } from components("./components")

`componentsWith(dir, kit)` also resolves tags in the folder `kit`, after the
siblings and the imported providers. A folder the script imports as a namespace
answers the tags that name it, so a component may wrap one of the same name:
`import * as base from components("std/components")`, then `<base.Tabs>`.

A `.vyx` file has three sections:
  <script>   -- optional: a `props { name: Type, ... }` block (the view fn's
               parameters; `name: Type = expr` may be left out of a call, and
               `///` lines above an entry say what it is),
               `import` lines (copied as written, so a
               relative path resolves beside the `.vyx`; a name a sibling
               already imports from the same path is dropped), a
               `state { name: Type = value, ... }` block, and plain
               `fn`/`let`/`type` helpers (module-private). `let mut` is
               refused: it would be one variable for every copy. Two
               components may declare the same name, each its own.
  <template> -- exactly one root element, compiled to the view fn body. A `v-if`
               with a `v-else` is a root too: each branch is one.
  <style>    -- optional, last: CSS scoped to the component. A component with a
               block stamps `data-v-<id>` on every element its template writes,
               where `id` is 8 hex digits of the FNV-1a hash of the file's
               `appPath`. The last compound of each selector gains
               `[data-v-<id>]` before its pseudo-classes, so `.row:hover`
               becomes `.row[data-v-<id>]:hover`. A child component's root also
               carries its caller's id, so a caller styles that root and
               nothing inside it. `:global(s)` is written as `s` and opts out
               of the scope from where it stands. The rules inside `@media` and
               `@supports` are scoped; every other at-rule, `@keyframes` among
               them, is copied as written. A CSS syntax error is a refusal at
               its line and column. Only in a component with a block, the
               compiler warns of a class the template names that no source
               defines (the block, a sheet a layout links, a `stylesheets`
               glob), unless the module is themed, and of a rule whose class
               the template never names, unless a `:class` builds classes at
               run time (`vyrn_frontend::classes`).

Every written module exports `vyxCss() -> Array<String>`: one chunk of scoped
rules per component with a block, in directory order, then the chunks of each
components module its scripts import. `std/ui`'s router serves the
chunks of every page, layout and error page it routes, each once, at
`/vyx.css` from `route` (the `routes()` mount tree holds pages only), and links that sheet first in every document's head when it holds a
rule. A component only a client program reaches is outside the server's
router: serve its `vyxCss()` from the server by hand.

Template grammar (Vue-flavored):
  {{ expr }}                  -> text((expr).toString())     (escaped)
  v-html="expr"               -> Raw(expr) as the element's content; `expr` is a
                                `Markup`, which `Raw` never escapes
  <slot/> / <slot name="x">fallback</slot>  -> what the caller put in the slot, or
                                the fallback when that is nothing. A child fills a
                                named slot with `slot="x"`; the view holds it as
                                `slot_x: Array<Html>`, the unnamed one as `children`
                                (a slot takes a `name` and a `v-if` chain only)
  v-if="c" / v-else-if="c" / v-else   -> nested Empty-elided conditionals; a
                                v-else-if/v-else must be the next element
                                sibling (whitespace and comments between are
                                fine)
  v-for="x in expr"  (+ required :key="expr")   -> keyed loop; neither it nor a
                                `v-if` goes on a `<template>`, which a browser
                                does not show
  :name="expr"  (incl. :class, :value)          -> dynamic attribute: the text of
                                any `std/attr:AttrText`, and nothing for `None`;
                                a `Bool` for one HTML reads by presence (`disabled`)
  name="..."                  -> static attribute (`class` is checked when
                                themed)
  <Capitalized :p="e" q="s" r/> / <Capitalized>...</Capitalized>  -> component
                                call: a prop by its name, `true` for a bare one;
                                `class`, `@event` and a hyphenated attribute that
                                is no prop land on the component's root element
  <List @select="open(event)"/>  -> the prop `onSelect: fn(T)` of the component,
                                which calls it with what the code reads as
                                `event`; a prop of type `fn()` hands it nothing
  @click="remove(item.id)"    -> On(event, handler): the code runs on the event,
                                which it reads as `event` (`event.key`, see
                                `std/event`). It may use the props, the loop
                                variables and the names of the script, and it
                                changes state through a function

State. The `state` block says what each copy of the component keeps between
renders. The template and the code of an event read it as `state`, only the code of
an event may write it, and a function of the script takes it as `state: modify State`:

  <script>
  props { title: String, open: Bool }
  state { open: Bool = open, count: Int64 = 0 }

  fn toggle(state: modify State) {
      state.open = !state.open
      state.count = state.count + 1
  }
  </script>
  <template>
  <section>
    <button @click="toggle(state)">{{ title }}</button>
    <p v-if="state.open">Opened {{ state.count }} times</p>
  </section>
  </template>

A copy is known by its place in the template and the `:key` of each `v-for` around
it, so a row that moves keeps its state and one that goes loses it. A starting value
follows the props until an event changes the copy. State is stored as JSON
(`std/viewstate`), so its type must be one `toJson` takes, and a changed copy is read
back on each render: large data belongs in a module. A view called from Vyrn code
twice is one copy; `popup_at(place, ...)` takes the place that tells two apart.
The view of a component with state reads module state, which
`vyrn serve --workers` refuses.

Whitespace: an all-whitespace run that spans a newline is dropped; a
same-line whitespace run is one space; other runs collapse to single spaces.
`<!-- ... -->` comments are inert, and a lone `{` in text is literal. The grammar
is `std/vyx.syntax`, and each of its rows has its sentence in `std/vyx.errors`.

Every generation failure is a `std/diag` report at the `.vyx` line it came
from. `vyrn emit-gen <file>` shows the synthesized module.

Generation-time components. A capitalized tag resolves first
against sibling `.vyx` files, then against names the `<script>` sections
import. An imported name is a provider: `std/vyx` emits a nested generator
import that runs the imported `gen fn` with the tag's attributes as constant
arguments, and splices its output where the tag stood.

  <script>
  import { Icon } from "./icon-provider"
  </script>
  <template>
  <p><Icon name="brand:github" label="GitHub"/></p>
  </template>

A provider is an ordinary module that exports a `gen fn` of this shape:

  export gen fn <TagName>(attrs: String, file: String, line: Int64, col: Int64) -> Code

  attrs  the tag's static attributes as a JSON object of strings, in source
         order, written by `std/json` so `std/jsonread` reads it back exactly;
         `{}` when there are none.
  file   the `.vyx` file the tag was written in.
  line   the tag's 1-based line in that file.
  col    always 1: a template node carries no column.

The generated module must export

  export fn provide() -> Html

which `std/vyx` calls at the tag site through a namespace alias it mints.
The name is not `render`: a user function named after a surface builtin
shadows it program-wide, so it would break `render` here.

A provider tag takes static attributes only and no children; `:attr`,
`@event` and children are diagnostics. Compute a value in a sibling `.vyx`
component instead. The provider runs in its own sandbox and cache entry, and
anchors its own reports at the `file`/`line` it is given. `std/vyx` cannot
check the provider's shape, because a template-named provider is outside its
read roots; a wrong shape fails the emitted import with the loader's
diagnostic.

## VyxSpan

```vyrn
type VyxSpan = { text: String, line: Int64, col: Int64 }
```

Text of a `.vyx` file and the 1-based line and column it starts at there.

## VyxTemplate

```vyrn
type VyxTemplate = { nodes: Array<vx.VyxNode>, err: String }
```

The parsed `<template>` of a `.vyx` source: its top-level nodes in the tree
`std/vyx.syntax` writes, and in `err` the sentence of the row that stopped the
parse, or `""`.

## vyxParseTemplate

```vyrn
fn vyxParseTemplate(source: String) -> VyxTemplate
```

Parses the `<template>` section of the `.vyx` text `source` into its tree, for a
generator or a checker such as `std/vyx-hints`. It reads no props or imports,
resolves no component and groups no directive: `v-if`, `v-for` and `v-html` stay
attributes, a comment is no node, and `<slot/>` is an element. `err` is set when
`source` has no `<template>`, or it does not parse. Call it during generation only.

A generator that writes the outline of a template, saved as `outline.vyrn`:

```vyrn
import { syntax } from "std/syntax"
import * as vx from syntax("std/vyx.syntax")
import { vyxParseTemplate } from "std/vyx"

/// ` :name` for each bound attribute in `attrs`.
gen fn bound(attrs: Array<vx.VyxAttr>) -> String {
    let mut out = ""
    for a in attrs {
        if let Some(mark) = a.dyn {
            out = out + " :" + a.name.text
        }
    }
    return out
}

/// One line per element, depth first: its tag, its offset and bound attributes.
gen fn walk(nodes: Array<vx.VyxNode>) -> String {
    let mut out = ""
    for n in nodes {
        if let VyxNodeVyxElem(e) = n {
            out = out + e.tag.text + ":" + e.start.toString() + bound(e.attrs) + "\n"
            if let Some(kids) = e.body {
                out = out + walk(kids.nodes)
            }
        }
    }
    return out
}

/// Writes `outlineOf() -> String`: the outline of `source`, or why it does
/// not parse.
export gen fn outline(source: String) -> Code {
    let t = vyxParseTemplate(source)
    let text = if t.err != "" { t.err.copy() } else { walk(t.nodes) }
    return vyrn"export fn outlineOf() -> String { return \{text} }"
}
```

A program that prints `ul:11` and `li:18 :class`:

```vyrn
import { outline } from "./outline"
import { print } from "std/io"
import { outlineOf } from outline("<template>\n<ul>\n  <li :class=\"c\">{{ x }}</li>\n</ul>\n</template>")

fn main() -> Int64 {
    print(outlineOf())
    return 0
}
```

## ComponentApi

```vyrn
type ComponentApi = { props: Array<ComponentProp>, slots: Array<String>, why: String }
```

What a caller of a component writes: its props, and the names of its slots, "" for
the unnamed one. `why` is the first fault that stops its compile, "" for none.

## ComponentProp

```vyrn
type ComponentProp = { name: String, ty: String, dflt: Option<String>, doc: String }
```

A prop, its type and its default as the script spells them. `doc` is the text of the
`///` lines above it.

## componentApi

```vyrn
fn componentApi(path: String) -> ComponentApi
```

What the component in the `.vyx` file at `path` takes.

## components

```vyrn
fn components(dir: String) -> Code
```

Compiles every `<Name>.vyx` under `dir` into one module exporting one view
per component. `class` is unchecked; `componentsThemed` checks it.

## componentsThemed

```vyrn
fn componentsThemed(dir: String, theme: String) -> Code
```

[`components`](#components) with a theme: the module imports `tw(<theme>)` as
`vyxTheme`, a static class literal is checked against `Tw` at compile time
at its `.vyx` position, and a dynamic `:class` is coerced at run time.
`theme` resolves relative to the importing module, like `dir`.

## componentsWith

```vyrn
fn componentsWith(dir: String, kit: String) -> Code
```

[`components`](#components) with a kit: a directory of `.vyx` components the ones in `dir` call
too. A tag resolves to a sibling file, then to an imported provider, then to a file
of the kit. A `theme.json` in the kit is the theme of both. `kit` resolves relative
to the importing module, like `dir`, and a kit of `std` is spelled `std/<name>`.
