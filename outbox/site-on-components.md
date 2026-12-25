kind: pr
head: site-on-components
base: main
title: feat(site)!: the site is built from the component library

The site's pages take their navigation, tabs, copy boxes, menus and theme button from `std/components`, and three more pages read their rows and texts from data files.

## What changed

- `pagesWith(dir, own, kit)` gives a router the site's own component folder beside a kit. A plain tag is looked for in the page's folder, then in `own`, then in the kit, through the one list that `<base.Tabs>` tags use.
- `site/app/parts` holds the site's own components. `tabs.js`, `rail.js` and `theme.js` are deleted, and `web/vyrn-ui.js` does their work.
- `writeStatic` also writes the files the router serves to its pages, as bytes, and a document at each address that moved. Six redirect pages are deleted, and the addresses are rows of `site/site.von`.
- Editors, Why Vyrn and Benchmarks read typed VON files. Guide, Web and Tooling share one `[area]` landing page.
- A generator given the working directory (`"."`) can read the files there.

BREAKING CHANGE: `pagesWith`, `pagesClientWith` and `pagesStaticWith` take the site's own component folder before the kit, `""` for none. `pagesThemed` and `pagesClientThemed` are gone: a kit's `theme.json` is its theme. A URL helper's name ends in its route's parameters (`hrefUsersId`). A `StaticSite` has the field `moved`.

## Numbers

| | before | after |
|---|---|---|
| lines of `.vyrn`, `.vyx`, `.js` and `.css` in `site/`, without tests and guide programs | 16,359 | 15,662 |
| pages compared with main's site by full-page screenshot, light at 1440 and dark at 390 | | 42 |
| of those, equal in every pixel | | 38 |
| allocations over 0.1% above main, of 320 roots | | 0 |
| corpus roots whose output moved | | 0 |

Allocations leave out 30 roots that one of the two binaries refuses, `site/export.vyrn` among them, because it uses the new `pagesStaticWith`.

The other four pages: Docs and the `std/ui` page show the changed exports, the import graph's pager loses its link to itself, and the home page is an animation that also differs between two runs of main. A moved address is now a small document with its target's title and tags, without page data.

## Gates

- [x] `cargo fmt --all --check`
- [x] `cargo build --release -p vyrn-cli`, 0 warnings
- [x] `cargo nextest run --release --workspace`: 2,220 of 2,220. LSP 190, site 98 and browser 123 pass
- [ ] ignored suites with `VYRN_WASM_MANIFEST=check`: the wasm hashes equal main's and the pins are rewritten, the rest is left to CI
- [x] corpus diff against main: one new root (`site/app/say.vyrn`), one deleted (`site/app/redirects.vyrn`), none moved
