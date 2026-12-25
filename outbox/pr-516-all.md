kind: pr
number: 516
title: Vyx component library: shared folders, 16 headless and 14 styled components, HTML checked at compile time

Vyx components can be shared between projects, std ships 30 of them, and faults of nesting, ids, names, variants and colour contrast are refused when the program is compiled.

It replaces #512, whose commits are part of it. The design and the survey of reka-ui, nuxt-ui, nuxt/hints and html-validate behind it are in `docs/design/components.md`.

## What changed

- HTML's rules are data. `std/htmlspec.json` holds elements, attributes and content models, and `std/vyx-hints` judges the page a component renders, across component calls, named slots and shared folders.
- A component call can leave out a prop with a default, leave an attribute out with `None`, fill named slots, and pass `class`, `@event` and hyphenated names to the root element. `componentsWith(dir, kit)` lets a folder call the components of another.
- `std/components` holds 16 headless components: tabs, menu, dialog, disclosure, code block with copy, navigation tree, breadcrumb, pager, page contents, radio group, theme button and their parts. `web/vyrn-ui.js` adds arrow keys and copying, reads only attributes, and names no component.
- `std/theme` reads a design system from one JSON file. It writes a type per axis, so `color="eror"` does not compile, and computes the contrast of the pairs the file states for every combination in the light and the dark scheme.
- `std/uikit` holds 14 styled components over such a file: button, badge, alert, card, input, textarea, select, checkbox and switch, avatar, kbd, progress, skeleton, table and empty state. A field or a table without a name does not compile.
- Compiler fixes, each with a witness: a generic impl that only a bound reaches is built; a type with no impl of its own uses its base's, and a bound refuses a refinement type where a member could break its rule; a grammar literal is checked in a std module that is the root; a generator may read a file inside a std or dependency folder it was given; a generator's refusal shows its declared name; `why --proofs` keeps the source of a bound that a length gave.

## Numbers

| | before | after |
|---|---|---|
| `vyrn check examples/shelf/server.vyrn`, no generator cache, best of 5 | 1,369 ms | 1,760 ms |
| the same with the cache | 155 ms | 155 ms |
| recorded wasm of existing examples that moved | | 0, 2 examples added |
| allocations of `vyrn check`, the largest growth, `Allocs-Budget: 7.5%` | main refuses to build `boundgenericimpl` | +7.38% there, +2.40% `vyxdemo`, +1.30% the site |
| contrast readings of `std/uikit/ui.json` | | 60, each at its stated least |
| BREAKING: `:disabled="text"` | writes `disabled="text"` | refused, takes a `Bool` |

The message of 387d18f says 144 contrast readings. The number for that commit is 52, because a size does not change a colour.

Tabs, menus and dialogs were run by hand in Chromium with JavaScript on and off. Firefox and Safari are not tested, and CI has no browser test for them yet.

## Gates

- [x] `cargo fmt --all --check`
- [x] `cargo build --release -p vyrn-cli`, 0 warnings
- [x] `cargo nextest run --release --workspace`, 2129 of 2129
- [x] LSP tests, 203 of 203
- [x] the site exported and its node tests, 93 of 93
- [ ] ignored suites with `VYRN_WASM_MANIFEST=check` (CI)
- [ ] corpus diff against main, empty or explained (CI)
