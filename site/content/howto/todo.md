---
title: "A to-do list for the terminal"
description: "A command line program with options and help that saves its list in a file."
group: "Projects"
order: 2
---

## The list {#list}

[todolist](../../guide/todolist.vyrn)

1. `type Title = String where` The length is checked when the arguments are parsed or the file is read.
2. `items: modify Array<Item>` The function changes the caller's list.
3. `test "an item` No file is needed for the test, because this module does not read any.

## The command {#command}

[todo](../../guide/todo.vyrn)

1. `@cli` Generates `parseTodo` and `helpTodo` from the record.
2. `Missing => Ok([])` The first run starts with an empty list.
3. `Corrupt(issues)` A damaged file ends the program before it writes.
4. `writeAtomic(path` Replaces the file in one step. A crash during the write leaves the old list in place.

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
