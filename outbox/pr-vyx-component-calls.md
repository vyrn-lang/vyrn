kind: pr
head: vyx-component-calls
base: main
title: Vyx components: defaults, absent attributes, named slots, shared folders

A Vyx component can give its props defaults, leave an attribute out, take named slots, and be called from another folder, each checked at compile time.

It stands on #512, whose commits this diff shows until that merges.

## What changed

- `props { size: Size = Medium }` lets a call leave `size` out. A call that gives a prop the wrong type is refused at its `.vyx` line.
- `std/attr` states how a value becomes an attribute: `None` leaves it out, and an attribute HTML reads by presence, such as `disabled`, takes a `Bool` only. The list of those is data in `std/htmlspec.json`.
- A component's tag passes `class`, `@event` and hyphenated names to the component's root element, and a component may have another component as its root.
- `<slot name="title">fallback</slot>` is filled by a child with `slot="title"`. A child that names no slot of the component is refused. `std/vyx-hints` follows the slots when it checks nesting and ids.
- `componentsWith(dir, kit)` lets the components of `dir` call those of the folder `kit`, with the kit's own `theme.json`. Pages, layouts and error pages take a kit too, for `std/ui` to use.
- A generator may read a file inside a folder it was given under `std/` or a dependency's name. `appPath` answers such a file as spelled when it lies outside the project.
- The lowering builds a generic impl that only a bound reaches. `examples/boundgenericimpl.vyrn` stopped with "no lowering for the body" before.

## Numbers

| | before | after |
|---|---|---|
| `vyrn check examples/shelf/server.vyrn`, no generator cache, best of 5, against `std` before #512 | 1,369 ms | 1,760 ms |
| wasm rows of the examples that changed | | 0 of the rows, 1 added |
| BREAKING: `:disabled="text"` | writes `disabled="text"` | refused, takes a `Bool` |

## Gates

- [x] `cargo fmt --all --check`
- [x] `cargo build --release -p vyrn-cli`, 0 warnings
- [ ] `cargo nextest run --release --workspace` (CI)
- [ ] ignored suites with `VYRN_WASM_MANIFEST=check` (CI)
- [ ] corpus diff against main, empty or explained (CI)
