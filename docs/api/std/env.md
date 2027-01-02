# std/env

What a program is started with: its arguments, and the environment variables, the
settings a deployment hands it without changing it, such as a port or a database
address.

A program that reads a variable needs the `env` capability, so an artifact for a
page, which has no environment, is refused, and `vyrn why --capability env`
names the module that reads it.

## env

```vyrn
fn env(name: String) -> Option<String> effects env
```

The value of the environment variable `name`, matched byte for byte, or
`None` if it is not set or is not UTF-8. A variable set to nothing is
`Some("")`. The environment is read once: a change after the program started
is not seen.

## args

```vyrn
fn args() -> Array<String> effects args
```

The command line after the program's name, one element for each argument.
What is not UTF-8 in an argument is U+FFFD here.
`std/cli` reads options from it.
