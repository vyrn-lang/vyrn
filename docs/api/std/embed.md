# std/embed

A file's text, read while the program compiles and linked as a constant.

```vyrn
import { embedFile } from "std/embed"
import { embedded as motd } from embedFile("./motd.txt")
```

Data reads back typed: `fromJson<Config>(embedded())` decodes a `.json` file
against a record, so the file holds the facts and the type holds their shape.
The path is relative to the importing module, and an edit to the file compiles
the importer again.

## embedFile

```vyrn
fn embedFile(path: String) -> Code
```

Writes `embedded() -> String`, the text of the file at `path`. A file that
cannot be read is an error at the import.
