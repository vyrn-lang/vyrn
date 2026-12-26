kind: pr
head: site-vyx-section
base: main
title: feat(site)!: Vyx has its own section, and the components are part of it

The site's Components area becomes Vyx at `/vyx`, with its own entry in the top menu and pages on the `.vyx` format itself.

## What changed

- `site/content/components` moves to `site/content/vyx`. The groups are "Writing components" (new), "The component kit", and the component groups as before.
- Five pages describe the format: the file, templates, props with slots and events, state, and scoped styles. The first replaces `/web/components`.
- A demo component that takes props is shown as source alone, because there are no values to draw it with. Another demo on the page uses it.
- The top menu marks its entry from `site/site.von`: a menu row speaks for its own area, and the first area speaks for every area without a row. `masthead.js` reads that from the link and its hardcoded list of areas is deleted.
- The area's address and the site's origin stay data in `site/site.von`.

BREAKING CHANGE: `/components` and `/web/components` are gone, with no redirects.

## Numbers

| | before | after |
|---|---|---|
| pages in the section | 35 | 40 |
| `search.json`, bytes | under 111,000 | 111,458 |
| `search.json` gzipped, bytes | under 17,400 | 17,700 |
| corpus roots whose output moved, of 2,300 | | 0 |

The ceilings for the search index are raised to 114,000 and 18,200. Neither the compiler nor `std/` changes, so allocations and wasm stay as they are.

## Gates

- [x] `cargo nextest run --release --workspace`: 2,250 of 2,250. LSP 190, site 98 and browser 123 pass
- [x] `vyrn test` over `site/app` and `site/export.vyrn`; `vyrn fmt --check`; the markup rules
- [x] corpus diff against main: none moved
- [x] every example on the new pages is compiled, and each refusal they name was reproduced
- [ ] the rest of the ignored suites is left to CI; the pins are rewritten
