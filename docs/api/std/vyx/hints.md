# std/vyx/hints

Accessibility, security and performance rules for `.vyx` components.

The library holds no privilege: it parses with `std/vyx`'s
`vyxParseTemplate` and reports through `std/generator/hint-levels`, so a project swaps in
its own rules by changing one import. The second import runs the checks;
the namespace it binds is unused.

```vyrn
import { vyxHints } from "std/vyx/hints"
import * as _hints from vyxHints("./app/widgets")
```

To configure, pass the project's file; a generator reads only under the paths it
is given:

```vyrn
import { vyxHints } from "std/vyx/hints"
import * as _hints from vyxHints("./app/widgets", "", "./vyrn.von")
```

`vyxHints(dir, kit)` checks components that call those of a shared folder.

```vyrn
import type { Project } from "std/project"

Project {
    hints: ["perf/img-size": "off", "a11y/img-alt": "error"],
}
```

Only rules the templates' own text decides are here, and what HTML allows is
data, `std/html/specification`. Nesting and ids are judged with every component call
replaced by its template, so a button component inside a link is an error in
the file that puts it there. A rule that needs a rendered page or the author's
intent would fire when unsure.

## vyxHints

```vyrn
fn vyxHints(dir: String, kit: String = "", config: String = "") -> Code
```

Checks every `<Name>.vyx` under `dir`. Emits the reports and one declaration for
the import to bind.

`kit` is a folder of components the ones in `dir` call, as `std/vyx`'s
`components` takes one. A fault that only the two together make is reported under
`dir`; the kit's own files are not checked.

`config` is the project's `vyrn.von`, whose `hints` set the severities. If it
cannot be read or `policyOf` refuses it, that is an error and no file is
checked. Without one each rule has its default severity.
