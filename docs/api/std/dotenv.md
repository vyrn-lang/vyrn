# std/dotenv

`.env` files: the settings of a development machine, one `NAME=value` a
line, read into a `Map`.

```vyrn
import { print } from "std/io"
import { env } from "std/env"
import { exists } from "std/files"
import { readEnvFile } from "std/dotenv"

fn main() -> Int64 {
    let mut file: Map<String, String> = [:]
    if exists(".env") {
        match readEnvFile(".env") {
            Ok(settings) => {
                file = settings
            }
            Err(why) => {
                print(why)
                return 1
            }
        }
    }
    let port = file["PORT"] ?? "8080"
    print(env("PORT") ?? port.copy())
    return 0
}
```

A line ends in `\n`, `\r\n` or `\r`, and in a value it is a `\n`.

A blank line and one that starts with `#` say nothing, and `export` before a
name is skipped. A value ends at the line's end or at a `#` after a blank,
without the blanks around it. In `'..'` or in backquotes it is taken literally,
and in `".."` `\n`, `\r`, `\t`, `\"` and `\\` are escapes; each may span lines. A
`$` is a `$`: no value reads another variable. A name set twice has its last
value.

## parseEnvFile

```vyrn
fn parseEnvFile(text: String) -> Result<Map<String, String>, String>
```

The variables `text` sets, or a message with the number of the first line that is
wrong.

## readEnvFile

```vyrn
fn readEnvFile(path: String) -> Result<Map<String, String>, String>
```

The variables the file at `path` sets, or why it cannot be read or parsed.
