# std/vyx-hints

Accessibility, security and performance rules for `.vyx` components.

The library holds no privilege: it parses with `std/vyx`'s
`vyxParseTemplate` and reports through `std/hints`, so a project swaps in
its own rules by changing one import. The second import runs the checks;
the namespace it binds is unused.

```vyrn
import { vyxHints } from "std/vyx-hints"
import * as _hints from vyxHints("./app/widgets")
```

To configure, pass a JSON file; a generator reads only under the paths it
is given:

```vyrn
import { vyxHintsConfigured } from "std/vyx-hints"
import * as _hints from vyxHintsConfigured("./app/widgets", "./vyrn.json")
```

```json
{ "hints": { "perf/img-size": "off", "a11y/img-alt": "error" } }
```

Only rules the templates' own text decides are here, and what HTML allows is
data, `std/htmlspec`. Nesting and ids are judged with every component call
replaced by its template, so a button component inside a link is an error in
the file that puts it there. A rule that needs a rendered page or the author's
intent would fire when unsure.

## vyxHints

```vyrn
fn vyxHints(dir: String) -> Code
```

Checks every `<Name>.vyx` under `dir` at default severities. Emits the
reports and one declaration for the import to bind.

## vyxHintsConfigured

```vyrn
fn vyxHintsConfigured(dir: String, config: String) -> Code
```

[`vyxHints`](#vyxhints) under the `"hints"` object of the JSON document at `config`.
A config that cannot be read or is refused by `policyOf` is an error, and no
file is checked.
