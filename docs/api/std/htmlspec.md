# std/htmlspec

What HTML allows: its elements, their attributes and what each may hold.

The facts are data, `std/htmlspec.json` beside this module, and this module
gives them a type and answers questions about them. `std/vyx-hints` judges a
template by them. The vocabulary is `html-validate`'s and
`wooorm/html-element-attributes`'s, the ARIA names are `aria-query`'s, and the
content models are the HTML standard's.

## HtmlElement

```vyrn
type HtmlElement = { is: Option<Array<String>>, void: Option<Bool>, removed: Option<Bool>, opaque: Option<Bool>, operable: Option<Bool>, holds: Option<Array<String>>, never: Option<Array<String>>, within: Option<Array<String>>, attrs: Option<Array<String>>, removedAttrs: Option<Array<String>> }
```

One element. A missing field states no fact.

`is` lists its categories; `"interactive if href"` holds where the attribute is
written, and `"interactive unless type=hidden"` where it has not that value. An
element that is `transparent` holds what its parent may hold. `holds`, `never` and
`within` list element names and `@category` names: the children allowed, the
descendants refused at any depth, and the parents allowed. The contents of an
`opaque` element follow no rule here. An `operable` element answers a keyboard.

## HtmlSpec

```vyrn
type HtmlSpec = { elements: Map<String, HtmlElement>, attrs: Array<String>, aria: Array<String>, flags: Array<String>, events: Map<String, String>, urls: Array<String> }
```

The whole vocabulary: `attrs` are the global attributes, `aria` the closed ARIA
set, `flags` the attributes HTML reads by their presence alone, `events` the events
with the kind of each, whose handler `std/event` makes, and `urls` the attributes that hold a URL.

## htmlSpec

```vyrn
fn htmlSpec() -> HtmlSpec
```

The facts of `std/htmlspec.json`. It decodes the file on each call, so a caller
asks once and passes the answer on.

## htmlNames

```vyrn
fn htmlNames() -> Code
```

Writes what a generator asks for every attribute it meets, so that it need not decode
the file again: `isHtmlFlag(name) -> Bool`, whether HTML reads the attribute `name` by
its presence alone; `htmlEventNames()`, every event; and `htmlEventKind(name) ->
String`, the kind of one, or `""` for a name that is no event.

## specHas

```vyrn
fn specHas(list: Option<Array<String>>, name: String) -> Bool
```

Whether `list` holds `name`. A missing list holds nothing.

## specFlag

```vyrn
fn specFlag(flag: Option<Bool>) -> Bool
```

Whether a flag of an element is set.

## htmlElement

```vyrn
fn htmlElement(spec: HtmlSpec, tag: String) -> HtmlElement
```

The facts of `tag`, or an element that states none for a name HTML does not have.
