kind: pr
head: scrolling-never-blocks-links
title: Links work after scrolling, and Back works after a reload

Two faults stopped the navigation of the website, and of every app that uses `vyrn-nav.js`.

## What changed

- **Links after scrolling.** `vyrn-nav.js` wrote the scroll offset into the browser history on every frame. A browser refuses every history change after about 200 in 10 seconds, so after some seconds of scrolling a click did nothing. An entry now carries an id, written once, and the offsets stand in a map, kept in `sessionStorage` for the next document of the tab.
- **Scroll position after a reload.** A reload, or Back from another site, now returns to the offset. It started at the top before.
- **Back after a reload.** The site loads the navigator with the first link a reader comes near. Before that, Back between two soft-navigated pages changed the address and left the page. Such a page now loads the navigator at once.

## Numbers

| | before | after |
|---|---|---|
| `web/vyrn-nav.js`, lines | 911 | 938 |
| `site/public/widgets.js`, lines | 96 | 97 |
| history writes for 300 scrolled frames | 300 | 0 |
| `web/test/nav-scroll.test.mjs`, 4 cases, Chromium | 2 pass | 4 pass |
| the same in Firefox 162 | 1 passes | 4 pass |
| `site/test/navigator.test.mjs` | fails | passes |

## Gates

- [x] `node --test "web/test/*.test.mjs"` and the editor's tests
- [x] `node --test "site/test/*.test.mjs"`: 172 of 172
- [x] `vyrn test` on `site/export.vyrn` and `site/app/*.vyrn`
- [x] No compiler, `std` or pin file changes, so the Rust suites are left to CI
