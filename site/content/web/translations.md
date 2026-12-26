---
title: "Translations"
description: "Keep each language in a JSON file. A missing text or a wrong argument is a compile error."
group: "The page"
order: 5
---

## Messages {#messages}

A directory has one file for each language. This is `site/locales/en.json`:

```json
{
    "title": "Your cart",
    "greeting": "Hello, {$name}!",
    "items": ".input {$count :number}\n.match $count\none {{{$count} item}}\n* {{{$count} items}}"
}
```

[std/i18n](/docs/std/i18n.html) reads the directory when the program is built and writes a function for each message:

[translate](../../guide/translate.vyrn)

```console
$ vyrn run site/guide/translate.vyrn
Your cart: Hello, Ada! 1 item, 3 items, 5 items
Ваш кошик: Привіт, Ada! 1 товар, 3 товари, 5 товарів
```

`t("title")` takes only a key that exists. `tGreeting` takes a name because its message has one.

## Plurals {#plurals}

`.match` picks a text by the number, with the rules of the language. English has `one` and the rest, and Ukrainian has `one`, `few` and `many`. `*` is for every other case. The format is Unicode MessageFormat 2.

## What is checked {#checked}

The build fails when a language lacks a message that another has, when two languages disagree on an argument, and when a message cannot be read. The error names the file and the key.
