kind: pr
head: site-social-cards
base: main
title: feat(site): every page shares with a picture of its own data

Every address of the site gets its own 1200x630 preview picture, drawn from that page's data.

## What changed

- `site/app/card.vyrn` holds one record per page, `Card`. The social tags (`cardTags`, a list of `Html` nodes), the JSON-LD and the picture's markup are written from it.
- The picture shows a sample of the page's own data: a module's signatures, a chapter's first program and its output, a package's `vyrn add` command, the benchmark lanes, the import graph. A new module, chapter or package gets its card with no edit.
- `scripts/site-cards.mjs` photographs the cards with the runner's Chrome over the debugging pipe, so it needs no npm package. `site.yml` runs it after the export.
- The six redirecting addresses, such as `/compare`, carry their target's tags. They carried none.
- A package's description states its export count and does not repeat its title.

## Numbers

| | before | after |
|---|---|---|
| pages with a preview picture | 0 of 114 | 114 of 114 |
| redirecting addresses with social tags | 0 of 6 | 6 of 6 |
| pictures | none | 125 KB on average, under 300 KB each |
| site build | | about 25 s more on 4 cores |
| refusals lost / gained | | 0 / 0 |

## Gates

- [x] `vyrn test` on `site/export.vyrn` (36 passed) and the site modules it changes
- [x] `site/test/metadata.test.mjs`
- [x] pins rewritten: `card.vyrn` adds 22 rows to `fn-verdicts.tsv`; no other root's verdict moved
- [ ] CI on this pull request
