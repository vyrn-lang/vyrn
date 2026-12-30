---
title: "Translations"
description: "One JSON file for each language, with plural forms, and compile errors for missing messages."
group: "The page"
order: 5
---

## Messages {#messages}

Each language is a file in one directory. This is `site/locales/en.json`:

```json
{
    "title": "Your cart",
    "greeting": "Hello, {$name}!",
    "items": ".input {$count :number}\n.match $count\none {{{$count} item}}\n* {{{$count} items}}"
}
```

[std/i18n](/docs/std/i18n.html) generates a function for each message:

[translate](../../guide/translate.vyrn)

1. `from i18n("../locales")` Reads the directory at compile time.
2. `t("title")` A message without parameters, by its key.
3. `setLocale(En)` Sets the language of the messages that follow.

```console
$ vyrn run site/guide/translate.vyrn
Your cart: Hello, Ada! 1 item, 3 items, 5 items
Ваш кошик: Привіт, Ada! 1 товар, 3 товари, 5 товарів
```

`tGreeting` takes a name, because its message contains `{$name}`.

## Plurals {#plurals}

`.match` selects a text by the plural form of a number, following the rules of each language:

| Language | 1 | 3 | 5 |
| --- | --- | --- | --- |
| English | `one` | `*` | `*` |
| Ukrainian | `one` | `few` | `many` |

`*` covers all forms that are not listed. The syntax is Unicode MessageFormat 2.

## What is checked {#checked}

These are compile errors, with the file and the key:

- a message that one language has and another does not
- a message whose parameters differ between languages
- a message with a syntax error
