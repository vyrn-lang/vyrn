# std/dotenv

`.env` files: the settings of a development machine, one `NAME=value` a
line, read into a `Map`.

```vyrn
import { print } from "std/io"
import { env } from "std/env"
import { readEnvFile } from "std/dotenv"

fn main() -> Int64 {
    let file: Map<String, String> = match readEnvFile(".env") {
        Ok(m) => m,
        Err(_) => [:],
    }
    let port = file["PORT"] ?? "8080"
    print(env("PORT") ?? port.copy())
    return 0
}
```

A blank line and one that starts with `#` say nothing, and `export` before a
name is skipped. A value ends at the line's end or at a `#` after a blank,
without the blanks around it. In `'..'` it is taken as it stands, and in
`".."` `\n`, `\r`, `\t`, `\"` and `\\` are escapes; either may span lines. A
`$` is a `$`: no value reads another variable. A name set twice has its last
value.

## parseEnvFile

```vyrn
fn parseEnvFile(text: String) -> Result<Map<String, String>, String>
```

The variables `text` sets, or a sentence with the number of the first line
that sets none.

## readEnvFile

```vyrn
fn readEnvFile(path: String) -> Result<Map<String, String>, String>
```

The variables the file at `path` sets, or why it cannot be read or parsed.
