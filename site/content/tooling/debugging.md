---
title: "Debug a program"
description: "Stop a running program at a line, read its variables, and step through it."
group: "Commands"
order: 3
---

## Start it {#start}

Install the [VS Code extension](/tooling/editors.html) and open this program.

```vyrn
import { print } from "std/io"

fn largest(xs: Array<Int64>) -> Int64 {
    let mut best = 0
    for x in xs {
        if x > best {
            best = x
        }
    }
    return best
}

fn main() -> Int64 {
    print(largest([-3, -7]))
    return 0
}
```

It prints 0, which is not in the array. To find out why:

1. Click left of the line `if x > best {`. A red dot marks the breakpoint.
2. Click **Debug** above `main`, or press F5. The program stops at the breakpoint in the first turn of the loop.
3. Look at the Variables view. `best` is 0, and `x` is -3.

No element is above 0, and `best` keeps its first value. It has to start at `xs[0]`.

## Move on {#step}

From a stop, these keys continue the program:

| Key | Command | Runs to |
| --- | --- | --- |
| F5 | Continue | the next breakpoint |
| F10 | Step over | the next line of this function. A call is one step |
| F11 | Step into | the first line of the function called here. A call into `std` is one step |
| Shift+F11 | Step out | the return of this function |

The Call Stack view lists the calls that led here. A click on one shows its line and its variables.

## Stop only when it matters {#conditions}

A right click left of a line number offers two more kinds of breakpoint:

- A conditional breakpoint stops only if its expression is true, such as `x < 0 && best == 0`.
- A logpoint prints a line and does not stop. `turn {x}, best {best}` prints both values.

The Watch view takes the same expressions: names, fields, elements and operators. A function call is refused.

## Stop at a failure {#failures}

A program that fails, such as at an index outside an array, stops at the line that failed, with its variables still there. The box **Failures** under Breakpoints turns this off.

## Choose the arguments {#launch}

Without a `launch.json`, F5 debugs the open file. An entry in it names the file and what the program is given:

```json
{
  "type": "vyrn",
  "request": "launch",
  "name": "Import a file",
  "program": "${workspaceFolder}/src/main.vyrn",
  "args": ["data.csv"]
}
```

A file with a `handle` function starts as a server, and a breakpoint in `handle` stops at each request.

Another editor that speaks the Debug Adapter Protocol starts `vyrn debug` as its adapter.
