---
title: "Translations"
description: "One JSON file for each language, with plurals, links, prices and dates, and compile errors for missing messages."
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

## The language of each request {#server}

`setLocale` changes the language of the whole program. Use it in a program with one reader, such as a page in the browser. A server has many readers at once, and passes the language with each message:

[translate-server](../../guide/translate-server.vyrn)

1. `Locale` The type of a language, with one value for each file.
2. `locale: language` The last argument of every message. Without it, a message is in the language of `setLocale`.

```sh
vyrn serve site/guide/translate-server.vyrn
```

```console
$ curl localhost:8080/en
Hello, Ada!
$ curl localhost:8080/uk
Привіт, Ada!
```

If a request calls `setLocale` and then waits, another request can change the language before the answer is written.

## Plurals {#plurals}

`.match` selects a text by the plural form of a number, following the rules of each language:

| Language | 1 | 3 | 5 |
| --- | --- | --- | --- |
| English | `one` | `*` | `*` |
| Ukrainian | `one` | `few` | `many` |

`*` covers all forms that are not listed. The syntax is Unicode MessageFormat 2.

## Links and other tags {#tags}

A tag marks the part of a message that becomes a link, a bold word or a component. Each translation places it where its sentence needs it:

```text
en.json  I accept {#terms}the terms{/terms}.
uk.json  Приймаю {#terms}умови{/terms}.
```

The program says what each tag is. It passes a function from the content between the tags to new content:

[translate-tags](../../guide/translate-tags.vyrn)

1. `text -> link("/terms", text)` Makes the link. `std/i18n` has no tags of its own.
2. `tAcceptText()` The same message as plain text, for a title or an email.

- `{#icon/}` is a tag with no text in it. Its argument is a function without parameters.
- The content can be any type with an `impl FromString`, such as `Html`.
- A translation file holds no HTML: `<b>` in a message is shown as text.

## Translations in a template {#templates}

In a `.vyx` template, a message is a tag. Its attributes are the values, and each child with a `slot` says what the tag of that name is:

```vyx
<script>
import { i18n } from "std/i18n"
import * as msg from i18n("../locales")
props { name: String }
</script>
<template>
<form>
  <h1><msg.welcome :name="name"/></h1>
  <p>
    <msg.accept>
      <a slot="terms" href="/terms"></a>
    </msg.accept>
  </p>
</form>
</template>
```

- The child can be an element or a component: `<Link slot="terms" to="/terms"></Link>`. A component shows the text at its `<slot/>`.
- The translated text comes after what the child already holds, such as an icon.
- A child for a tag without text closes itself: `<Icon slot="icon"/>` for `{#icon/}`.
- A missing child and a misspelled `slot` are compile errors.
- The attribute `:locale` is the language: `<msg.welcome :name="name" :locale="language"/>`.

## Prices, dates and numbers {#formats}

A function in a placeholder writes its value as the language does:

```text
en.json  Order of {$day :date length=long}: {$total :currency}, {$off :percent} off
```

[translate-formats](../../guide/translate-formats.vyrn)

| Function | Takes | Options |
| --- | --- | --- |
| `:number`, `:integer`, `:percent` | Any number, `Decimal` and `BigInt` | `maximumFractionDigits`, `signDisplay`, `useGrouping` |
| `:currency` | `Money`, or a number with `currency=UAH` | `currencyDisplay`, `fractionDigits` |
| `:date` | `Civil` or `DateTime` | `fields`, `length` |
| `:time`, `:datetime` | `DateTime` | `precision`, `hour12` |
| `:list` | `Array<String>` | |

- Options go after the name: `{$day :date fields=month-day length=short}`. A wrong one is a compile error that lists the right ones.
- A moment in time needs a zone first: `zone.dateTime(now())` with [std/time/zone](/docs/std/time/zone.html).
- Your own price or number type works with an `impl Priced` or `impl Figures` from [std/i18n/message-values](/docs/std/i18n/message-values.html).

The formats of 420 locales come from Unicode CLDR. A page holds only those that its messages use: a second language adds less than 1 KB, compressed.

## Messages for failed rules {#rules}

A rule of a type can have a name:

[booking](../../guide/booking.vyrn)

The message of `adult` has the key `rules.Booking.age.adult` and can use the numbers of the rule:

```text
en.json  You must be at least {$min} years old.
uk.json  Потрібно щонайменше {$min} років.
```

`ruleMessages` joins the messages with the types of a module:

[translate-rules](../../guide/translate-rules.vyrn)

1. `ruleMessages("../locales", "./booking")` The directory of the messages and the module of the types.
2. `issueAt(issues, "age")` The message for a field, or an empty text if the field is fine. A form shows it beside the input.

The server sends the name and the numbers of the rule, and the page makes the text in the reader's language:

| Key | Used for |
| --- | --- |
| `rules.Booking.age.adult` | the rule `adult` of the field `age` |
| `rules.Booking.inOrder` | a rule of the whole record |
| `rules.json.missing`, `rules.json.type` | a missing field, a value of the wrong type |
| `rules.invalid` | every rule without a name |

[Many problems at once](/guide/errors.html#validation) shows the names and numbers themselves.

## What is checked {#checked}

These are compile errors, with the file and the key:

- a message that one language has and another does not
- a message whose parameters or tags differ between languages
- a tag that is not closed
- a parameter or a tag with the name `locale`
- a message with a syntax error
- a named rule without a message, for a module given to `ruleMessages`
- a message of a rule that reads a number the rule does not have
