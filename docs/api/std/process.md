# std/process

Other programs, and the end of this one: `runCommand` starts a program and
waits for it, `stopSignal` waits to be asked to stop, and `exit` ends this
program.

```vyrn
import { print } from "std/io"
import { Command, runCommand } from "std/process"

fn main() -> Int64 {
    match await runCommand(Command.of("git", ["rev-parse", "HEAD"])) {
        Ok(done) => print(done.text()),
        Err(e) => print(e.reason()),
    }
    return 0
}
```

A program that calls `runCommand` or `stopSignal` needs the `process` capability, which a page's
artifact lacks.

## Piped

```vyrn
type Piped = { input: Array<UInt8> }
```

The program reads `input` as its standard input, and what it writes comes
back in the `CommandOutput`.

## Shared

```vyrn
type Shared = {  }
```

The program reads and writes this program's own standard streams, as in a
shell, and its `CommandOutput` holds no bytes.

## Streams

```vyrn
type Streams = Piped | Shared
```

Where a program's standard streams lead.

## Command

```vyrn
type Command = { program: String, args: Array<String>, folder: Option<String>, variables: Map<String, String>, streams: Streams }
```

A program to start.

`program` is a name to look up on `PATH`, or a path, which holds a `/` and
starts from this program's folder. No shell reads `args`, so each is one argument,
even with spaces or quotes in it. The program starts in `folder`, or in this program's
folder if `folder` is `None`. It gets this program's environment with
`variables` over it, whose names hold no `=`.

## Command.of

```vyrn
fn Command.of(program: String, args: consume Array<String>) -> Command
```

`program` with `args`, in this program's folder and environment, with
nothing to read and its output kept.

## CommandOutput

```vyrn
type CommandOutput = { code: Int64, stdout: Array<UInt8>, stderr: Array<UInt8> }
```

How a program ended: its exit code, 128 plus the signal's number if a
signal ended it, and what it wrote.

## CommandOutput.text

```vyrn
fn CommandOutput.text(self: CommandOutput) -> String
```

Standard output as text without the newline at its end, "" if it is
not UTF-8.

## CommandOutput.errorText

```vyrn
fn CommandOutput.errorText(self: CommandOutput) -> String
```

Standard error as `text` gives standard output.

## CommandMissing

```vyrn
type CommandMissing = {  }
```

## CommandDenied

```vyrn
type CommandDenied = {  }
```

## CommandFailed

```vyrn
type CommandFailed = { why: String }
```

## CommandError

```vyrn
type CommandError = CommandMissing | CommandDenied | CommandFailed
```

Why a program did not start or was stopped. `CommandMissing`: there is no
program of that name. `CommandDenied`: this program may not run it. `CommandFailed`: any other
reason, in words.

## CommandError.reason

```vyrn
fn CommandError.reason(self: CommandError) -> String
```

The reason in words.

## runCommand

```vyrn
fn runCommand(c: Command) -> Result<CommandOutput, CommandError>
```

Starts `c` and waits until it ends. An exit code other than 0 is an `Ok`
too: only a program that did not start is an `Err`, and one that wrote more than
256 MiB to one of its outputs, which is killed. A `race` or `timeout`
that cancels the wait kills the program. It kills that one alone: a program
it started runs on, and nobody reads what that one writes.

The wait also lasts until no program holds the two outputs. So a program left in
the background holds it up, unless its own outputs lead elsewhere:
`server > log 2>&1 &`.

## exit

```vyrn
fn exit(code: Int64) -> Never effects trap
```

Ends the program here with exit code `code`, taken modulo 256: the code after
the call never runs, no task ends first, and nothing is released. What was
printed is written first. In a server the whole program ends, not one
request. A `main` that returns its code ends the program too, once its tasks
ended.

## Interrupt

```vyrn
type Interrupt = {  }
```

Ctrl+C.

## Terminate

```vyrn
type Terminate = {  }
```

The system or a supervisor asks the program to end: SIGTERM, or a closed
console window.

## StopSignal

```vyrn
type StopSignal = Interrupt | Terminate
```

Which way the program was asked to stop.

## stopSignal

```vyrn
fn stopSignal() -> StopSignal
```

Waits until the program is asked to stop, and answers how. While a task
waits here, the request does not end the program; the next one does, unless
a task waits again. So a program may finish its work after the first Ctrl+C,
and a second one still ends it. A request that came for a wait that was
cancelled goes to the next call.
