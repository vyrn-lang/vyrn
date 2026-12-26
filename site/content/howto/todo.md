---
title: "A to-do list for the terminal"
description: "A command with options and help, a list that survives between runs, and tests."
group: "Projects"
order: 2
---

## The list {#list}

This module knows nothing of files or arguments, so its test needs neither.

[todolist](../../guide/todolist.vyrn)

`Title` has a rule. Only the reading of the arguments checks whether a title is empty.

## The command {#command}

[todo](../../guide/todo.vyrn)

- `@cli` writes `parseTodo` and `helpTodo` from the record.
- If the file is damaged, `loadFile` returns an error, and the program stops before it overwrites the list.
- `writeAtomic` leaves the old file whole if the program stops in the middle.

## Try it {#run}

```sh
vyrn run site/guide/todo.vyrn --add milk
vyrn run site/guide/todo.vyrn --add bread
vyrn run site/guide/todo.vyrn --done 1
```

The last one prints:

```text
1. [x] milk
2. [ ] bread
```

A wrong value is refused before the list is read:

```console
$ vyrn run site/guide/todo.vyrn --add=
add: option `--add` expects text, 1 to 80 bytes long
```

`vyrn build site/guide/todo.vyrn -o todo` makes one file that you can copy to another machine of the same kind.
