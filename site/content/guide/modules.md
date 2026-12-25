---
title: "Modules and imports"
description: "A file is a module. `export` decides what leaves it, and an import names what it takes."
group: "Abstractions"
order: 3
---

## Importing {#imports}

`import { a, b } from "std/strings"` takes two names. `import * as math from "std/math"` takes the module under one name and reaches its exports as `math.min`.

Two linked modules may both export `parse`. A module that imports both flat cannot tell them apart, so the compiler refuses it and suggests the namespace form by name.

A remote import names `github:`, `gist:` or `https:`. It is pinned in `vyrn.lock` and cached under `~/.vyrn`. `--offline` refuses to fetch, and [Projects and dependencies](/tooling/projects.html) covers the rest.

[imports](../../guide/imports.vyrn)
