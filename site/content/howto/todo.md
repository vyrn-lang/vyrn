---
title: "A to-do list for the terminal"
description: "A command line program with options and help that saves its list in a file."
group: "Projects"
order: 2
---

## The list {#list}

[todolist](../../guide/todolist.vyrn)

The module has no code for files or arguments, and its test uses an array.

`add` takes a `Title`. The length is checked where a `Title` is created, which is when the arguments are parsed or the file is read.

## The command {#command}

[todo](../../guide/todo.vyrn)

`@cli` generates `parseTodo` and `helpTodo` from the record. `run` loads the list, applies the options and saves it.

If the file is damaged, `load` returns an error and the program ends before it writes. `writeAtomic` replaces the file in one step, and a crash during the write leaves the old list in place.

## Try it {#run}

```sh
vyrn run site/guide/todo.vyrn --add milk
vyrn run site/guide/todo.vyrn --add bread
vyrn run site/guide/todo.vyrn --done 1
```

The third command prints:

```text
1. [x] milk
2. [ ] bread
```

An empty title is refused:

```console
$ vyrn run site/guide/todo.vyrn --add=
add: option `--add` expects text, 1 to 80 bytes long
```

`vyrn build site/guide/todo.vyrn -o todo` creates an executable. It runs on machines with the same operating system and processor type.
