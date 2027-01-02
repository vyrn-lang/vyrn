# std/generator/vyrn-hints

A rule for Vyrn code that `vyrn check` reports only where a project asks for it.

A project turns it on by importing it in one module. `vyrn check` of that module
then checks every `.vyrn` file under the folder:

```vyrn
import { vyrnHints } from "std/generator/vyrn-hints"
import * as _hints from vyrnHints("./app")
```

`style/if-chain` finds three or more branches that compare one value with constants:

```vyrn
if unit == "px" {
    return 1.0
} else if unit == "rem" {
    return 16.0
} else if unit == "pt" {
    return 1.33
}
```

A `match` states the value once. "Turn into `match`" in the editor writes it. Bounds
such as `c >= '0' && c <= '9'` count as a constant, because `'0'..='9'` is a pattern.

It is a warning unless the project sets another level in its `vyrn.von`
(`std/generator/hint-levels`), which `vyrnHints("./app", "./vyrn.von")` reads:

```vyrn
import type { Project } from "std/project"

Project {
    hints: ["style/if-chain": "error"],
}
```

`// vyrn-ignore style/if-chain: why` on the line of the first `if`, or on the line
above it, keeps one chain as it is.

## vyrnHints

```vyrn
fn vyrnHints(dir: String, config: String = "") -> Code
```

Checks every `.vyrn` file under `dir`. Emits the reports and one declaration for the
import to bind, `vyrnHintsChecked()`, the number of files.

`config` is the project's `vyrn.von`, whose `hints` set the levels. If it cannot be
read or is no such document, that is an error and no file is checked. A file that
does not parse has no findings, since its own check says why.
