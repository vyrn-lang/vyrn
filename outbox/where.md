kind: pr
head: docs-where-values-live
title: docs(site): a page on copies, moves and storage

The guide says for every kind of type whether an assignment copies or moves it, and where its parts are stored.

## What changed

- New page "Copies, moves and storage", after Ownership: the rule as a table, then values that copy, a field that turns a copy into a move, storage, elements and fields, what a copy contains (the rules of #599), lambdas, and `vyrn why --cost`. Each program is run by the tests, and the refused one is checked against its message.
- `site/pictures.von` has a new kind of diagram, `Stores`: the cells inside a variable and the heap blocks they reach.
- The unions page has a section on what `any P` costs, with the same kind of diagram.
- The page for TypeScript readers said that `let b = a` moves every record. A record of numbers is copied.

## Numbers

Base: 6875444ed, the head of #600, which carries #599. Both merge before this.

| | before | after |
|---|---|---|
| guide pages | 33 | 34 |
| heap blocks, 1,000 records in an array of a union | | 1 |
| heap blocks, the same in an `Array<any P>` | | 1,001 |
| ceiling of search.json, raw | 189,000 | 192,000 |
| ceiling of search.json, gzipped | 31,500 | 32,500 |

No compiler or std file changes. Allocations of the site build were not measured.

## Gates

- `VYRN_PIN=write` on canon, fn-verdicts, parse-diagnostics and pagesays with the other pin suites, the wasm manifest, refusal and Lean export tests: 53 passed.
- `vyrn test` on site/export.vyrn and site/app: passed.
- Node tests of site/ and web/: 304 passed, with the search ceiling raised for the new page.
