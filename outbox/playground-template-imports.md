kind: pr
head: playground-template-imports
title: fix(site): the playground's templates import what they call

Every starter template of the playground compiles again.

## What changed

- The six templates in `site/app/play.vyrn` import `print` and `panic`. Without the imports the live playground refused all six.
- `site/test/playtemplates.test.mjs` compiles each template of the exported page with `play.wasm`, so a language change that breaks a template fails the site job. It fails on the page live on 2026-12-24.

## Numbers

| | before | after |
|---|---|---|
| templates that compile | 0 of 6 | 6 of 6 |
| lines, `site/app/play.vyrn` | 132 | 145 |
| refusals lost / gained | 0 | 0 |

## Gates

- [x] `vyrn fmt --check` and `vyrn test` on `site/app/play.vyrn`
- [x] `node --test site/test/play*.test.mjs`: 34 passed, with the live site's `play.wasm`
- [ ] The Site workflow, which builds `play.wasm` from this branch
