# std/web/utility-css

Theme-derived utility classes as a checked type. `utilityCss(theme)` reads
a flat `theme.json` at generation time and returns a module with `UtilityClass`
(one class; finite, so the LSP completes it), `UtilityClasses` (classes with
whitespace between them, or none), `cls(c: UtilityClasses) -> Attr`, and `css() -> String`, the baked stylesheet.
A literal passed to `cls` is checked against `UtilityClasses` at compile time.

```vyrn
import { utilityCss } from "std/web/utility-css"
import * as theme from utilityCss("./theme.json")
```

`theme.json` holds the values the classes are made of:

```json
{
  "colors":      { "brand": { "500": "#4f46e5" }, "white": "#ffffff" },
  "spacing":     { "0": "0", "1": "0.25rem" },
  "radius":      { "DEFAULT": "0.5rem", "full": "9999px" },
  "fontSize":    { "sm": "0.875rem" },
  "breakpoints": { "sm": "640px", "md": "768px" },
  "safelist":    ["book-card"]
}
```

Breakpoints may stand in any order. `radius.DEFAULT` drives the bare `rounded`. Safelisted names join the type
but get no CSS rule. An unknown top-level key, a non-string leaf, an unsafe
class name or an unsafe CSS value fails generation, naming the offender.

## utilityCss

```vyrn
fn utilityCss(theme: String) -> Code
```

Reads the flat `theme.json` and returns the typed module. A malformed theme
fails the load with a report naming the offending key.
