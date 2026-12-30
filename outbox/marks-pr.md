kind: pr
head: notes-beside-the-code
title: fix(site): what is drawn over a program scrolls with its code

On a phone the numbers of the notes lay on the code, and the green of an added line ended where the visible box did.

## What changed

- The box of a program scrolls. Its text, its colours and its marks are as wide as the longest line, so they cannot come apart. Before, a script copied the scroll position from one layer to the other, and only after the editor had loaded.
- A number stands after the last character of its line. The piece of code that the note quotes is underlined. Two notes on one line stand in order.
- `site/public/marks.js` keeps the numbers, underlines and green lines on their lines while the text is edited. They used to disappear on the first edit.
- `[hidden]` hides an element whose own rule sets `display`. The empty box for errors had left a gap of 16 px under each program.
- The head of a program shows the file name as it is spelled, not in capitals.

## Numbers

Base: 1a42a728b, the head of #603, which carries #602. Both merge before this.

| | before | after |
|---|---|---|
| node tests of site/ and web/ | 304 | 306 |

No compiler or std file changes. Allocations of the site build were not measured.

## Gates

- `site/test/marks.test.mjs` opens every page with notes in Chrome at 390 px, at both ends of a scroll, and edits a program: passed.
- Node tests of site/ and web/: 306 passed.
- The pin suites with `VYRN_PIN=write`, the wasm manifest, refusal and Lean export tests: 53 passed.
- `vyrn test` on site/export.vyrn and site/app: passed.
