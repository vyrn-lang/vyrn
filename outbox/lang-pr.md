kind: pr
head: docs-your-own-languages
title: docs(site): a page about your own languages

Adds the guide page "Your own languages", which says how a `.syntax` file becomes a parser, because no page of the site named such files.

## What changed

- New page `/guide/languages.html`: a grammar, the parser and the types it writes, errors with a line and a column, text that is checked while the program compiles, operators, and `languages` in `vyrn.json`. Four programs and one refused program stand behind it.
- `std/highlight` has the language `syntax`, so a grammar on a page or in a `CodeBlock` has colours.
- A page can show a file of `site/guide/` that is no program, with notes on its lines, as it shows a program.

## Numbers

- The raw search index ceiling goes from 232,500 to 236,000 bytes.
- One root of the wasm manifest moves: the example that holds every language of `std/highlight`.

## Gates

- 53 recorded-output tests, among them the run of each command a page shows
- `vyrn test` on `site/export.vyrn` and each `site/app/*.vyrn`
- the node tests of `site/test` and `web/test` in Chrome
- std's proof record, compared with a fresh proof of every module
