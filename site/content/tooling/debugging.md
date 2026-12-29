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

It prints 0, which is not in the array. Click left of the line `if x > best {` to set a breakpoint, then click **Debug** above `main`, or press F5. The program stops there in the first turn of the loop. The Variables view shows `xs`, `best` and `x`: `best` is 0, and `x` is -3. No element is above 0, so `best` keeps its first value. It has to start at `xs[0]`.

## Move on {#step}

- Continue (F5) runs to the next breakpoint.
- Step over (F10) runs to the next line of this function. It treats a call as one step.
- Step into (F11) enters the call on this line. Calls into `std` count as one step.
- Step out (Shift+F11) runs until this function returns.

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
