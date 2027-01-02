# std/vyx

The `.vyx` single-file component compiler, in comptime-pure Vyrn.

`components(dir)` reads every `<Name>.vyx` in `dir` at compile time and
synthesizes one module that exports one pure view function per component,
built from `std/html` calls. `std/web/pages`'s `pages` compiles `.vyx` pages,
layouts and error pages through `vyxPage`, `vyxLayout` and `vyxError`.
[`vyxParseTemplate`](#vyxparsetemplate) gives a generator or a tool the parsed `<template>`.

```vyrn
import { components } from "std/vyx"
import { itemRow, cart } from components("./components")
```

`components(dir, kit)` also resolves tags in the folder `kit`, after the
siblings and the imported providers. A folder the script imports as a namespace
answers the tags that name it, so a component may wrap one of the same name:
`import * as base from components("std/components")`, then `<base.Tabs>`.

A `.vyx` file has three sections:

- `<script>`, optional: the props, the state, the imports and the helpers.
- `<template>`: exactly one root element, compiled to the body of the view function. A
  `v-if` with a `v-else` is a root too, because each branch is one element.
- `<style>`, optional and last: CSS scoped to the component.

The script holds:

| Part | Meaning |
|---|---|
| `props { name: Type, ... }` | The parameters of the view function. A call may leave out `name: Type = expr`. The `///` lines above an entry describe it. |
| `state { name: Type = value, ... }` | What each copy of the component keeps between renders. |
| `import` lines | Copied as written, so a relative path resolves beside the `.vyx`. A name that a sibling already imports from the same path is dropped. |
| `fn`, `let` and `type` | Helpers private to the module. Two components may declare the same name, each its own. `let mut` is refused, because it would be one variable for every copy. |

A component with a `<style>` block stamps `data-v-<id>` on every element its template
writes, where `id` is 8 hex digits of the FNV-1a hash of the file's `appPath`. The block
is rewritten to match:

- The last compound of each selector gains `[data-v-<id>]` before its pseudo-classes:
  `.row:hover` becomes `.row[data-v-<id>]:hover`.
- The root of a child component also carries its caller's id. The caller styles that root
  and nothing inside it.
- `:global(s)` is written as `s`, and the selector has no scope from there on. Inside brackets,
  as in `.row:has(:global(.icon))`, only the part in it has none.
- The rules inside `@media`, `@supports`, `@container`, `@layer` and `@starting-style` are
  scoped. Every other at-rule, such as `@keyframes`, is copied as written.
- A CSS syntax error is refused at its line and column.

The compiler checks the classes of a component with a `<style>` block. It warns of a class
in the template that no source defines: the block, a sheet a layout links or a
`stylesheets` glob. A themed module has no such warning. It also warns of a rule whose
class the template does not name, unless a `:class` builds classes at run time.

Every written module exports `vyxCss() -> Array<String>`: one chunk of scoped
rules per component with a block, in directory order, after the chunks of each
components module its scripts import. `std/web/pages`'s router serves the
chunks of every page, layout and error page it routes, each once, at
`/vyx.css` from `route` (the `routes()` mount tree holds pages only), and links that sheet first in every document's head when it holds a
rule. A component only a client program reaches is outside the server's
router: serve its `vyxCss()` from the server by hand.

Template grammar (Vue-flavored):

| Template | Meaning |
|---|---|
| `{{ expr }}` | `expr.toString()` as text, escaped. |
| `v-html="expr"` | `Raw(expr)` as the content of the element. `expr` is a `Markup`, which `Raw` does not escape. |
| `<slot/>`, `<slot name="x">fallback</slot>` | What the caller put in the slot, or the fallback if that is nothing. A slot takes a `name` and a `v-if` chain only. |
| `slot="x"` on a child | Fills the slot named `x`. The view holds a named slot as `slot_x: Array<Html>` and the unnamed one as `children`. |
| `v-if="c"`, `v-else-if="c"`, `v-else` | One branch of the chain, or nothing. Each `v-else-if` and `v-else` is the next sibling element. Whitespace and comments may stand between. |
| `v-for="x in expr"` | A loop, with a required `:key="expr"`. A `<template>` takes neither a `v-for` nor a `v-if`, because a browser does not show it. |
| `:name="expr"` | An attribute from an expression, `:class` and `:value` included: the text of any `std/html/attributes:AttrText`, and no attribute for `None`. A `Bool` for an attribute that HTML reads by presence, such as `disabled`, adds or omits it. |
| `name="..."` | A fixed attribute. `class` is checked if the module is themed, and joins a `:class` of the same tag. Any other name twice is refused. |
| `<Card :p="e" q="s" r/>`, `<Card>...</Card>` | A component call. A prop is given by its name, and a bare one is `true`. A `class`, an `@event` and a hyphenated attribute that is no prop go to the root element of the component. There `@focus` and `@blur` hear each element it holds. |
| `<msg.accept :count="n"><a slot="terms" href="/terms"></a></msg.accept>` | A call of a function of the imported namespace `msg`, such as a message of `std/i18n`. An attribute and a child with a `slot` are each the argument of that name. The child is a tag of the message, whose text goes after the child's own content, or to the `<slot/>` of a component. A child that closes itself (`<Icon slot="icon"/>`) is a tag without text. |
| `<List @select="open(event)"/>` | The prop `onSelect: fn(T)` of the component. The code reads the argument of the call as `event`. A prop of type `fn()` has no `event`. |
| `@click="remove(item.id)"` | `On(event, handler)`: the code runs on the event and reads it as `event`, for example `event.key` (`std/html/events`). It may use the props, the loop variables and the names of the script. It changes state through a function. |

State. The `state` block says what each copy of the component keeps between
renders. The template and the code of an event read it as `state`, only the code of
an event may write it, and a function of the script takes it as `state: modify State`:

```vyx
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
```

A copy is known by its place in the template and the `:key` of each `v-for` around
it, so a row that moves keeps its state and one that goes loses it. A starting value
follows the props until an event changes the copy. State is stored as JSON
(`std/html/component-state`), so its type must be one `toJson` takes, and a changed copy is read
back on each render: large data belongs in a module. A view called from Vyrn code
twice is one copy; `popup_at(place, ...)` takes the place that tells two apart.
The view of a component with state reads module state, which
`vyrn serve --workers` refuses.

Whitespace: a run is one space, and a run with a line break between two elements, or at
an end of an element, is dropped. A `<pre>` and a `<textarea>` keep each space and line.
`<!-- ... -->` comments are inert, and a lone `{` in text is literal. A reference to a
character, such as `&nbsp;`, is refused: the character itself stands there. The grammar
is `std/vyx.syntax`, and each of its rows has its sentence in `std/vyx.errors`.

Every generation failure is a `std/generator/diagnostics` report at the `.vyx` line it came
from. `vyrn emit-gen <file>` shows the synthesized module.

Generation-time components. A capitalized tag resolves first
against sibling `.vyx` files, then against names the `<script>` sections
import. An imported name is a provider: `std/vyx` emits a nested generator
import that runs the imported `gen fn` with the tag's attributes as constant
arguments, and splices its output where the tag stood.

```vyx
<script>
import { Icon } from "./icon-provider"
</script>
<template>
<p><Icon name="brand:github" label="GitHub"/></p>
</template>
```

A provider is a module that exports a `gen fn` with the tag's name and these four
parameters. The module it writes exports `provide`, which returns the `Html` of the tag:

```vyrn
export gen fn Icon(attrs: String, file: String, line: Int64, col: Int64) -> Code {
    return vyrn"""
        import { Html, el, text } from "std/html"

        export fn provide() -> Html {
            return el("i", [], [text(\{attrs})])
        }
        """
}
```

- `attrs`: the tag's static attributes as a JSON object of strings, in source order, or
  `{}` if it has none. `std/json` writes it, and `std/json/reader` reads it back exactly.
- `file`: the `.vyx` file that holds the tag.
- `line`: the tag's line in that file, counted from 1.
- `col`: always 1, because a template node carries no column.

`std/vyx` calls `provide` at the tag through a namespace alias it makes. The name is not
`render`: a user function named after a built-in shadows it in the whole program.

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
generator or a checker such as `std/vyx/hints`. It reads no props or imports,
resolves no component and groups no directive: `v-if`, `v-for` and `v-html` stay
attributes, a comment is no node, and `<slot/>` is an element. `err` is set when
`source` has no `<template>`, or it does not parse. Call it during generation only.

A generator that writes the outline of a template, saved as `outline.vyrn`:

```vyrn
// outline.vyrn
import { syntax } from "std/generator/syntax"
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
fn components(dir: String, kit: String = "", theme: String = "") -> Code
```

Compiles every `<Name>.vyx` under `dir` into one module exporting one view
per component. Each path resolves relative to the importing module, and a
folder of `std` is spelled `std/<name>`.

`kit` is a folder of `.vyx` components the ones in `dir` call too. A tag
resolves to a sibling file, then to an imported provider, then to a file of the
kit.

`theme` is a theme file, and without one a `theme.json` in the kit is the theme
of both folders. With a theme the module imports `utilityCss(<theme>)` as `vyxTheme`, a
static class literal is checked against `UtilityClasses` at compile time at its `.vyx`
position, and a dynamic `:class` is coerced at run time. Without one no class
is checked.
