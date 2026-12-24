kind: pr
head: playground-compiler-worker
base: playground-project-analysis
title: perf(site): the playground's compiler leaves the page's thread

Typing in the playground no longer waits for the compiler, and Run reuses the one already loaded. Built on `playground-project-analysis`.

## What changed

- `play-compiler.js` compiles `play.wasm` once per page and shares two workers over it: one for colours and the cursor, one for check and compile.
- `play-runner.js` runs each program in a worker that holds no compiler.
- A keystroke is painted at once with the previous spans moved over the edit, and only changed lines are rebuilt.
- A compiler call that passes 15 seconds, such as a generator that never ends, ends its worker instead of hanging the tab.

## Numbers

Chromium, median of 10 keystrokes and of 3 runs, on `examples/vlog.vyrn` (419 lines) and `examples/simdbench.vyrn` (831 lines).

| | before | after |
|---|---|---|
| a keystroke, 419 lines | 21.9 ms | 9.5 ms |
| a keystroke, 831 lines | 33.6 ms | 15.7 ms |
| the same edit in a bare textarea | 3.3 / 5.4 ms | 3.3 / 5.4 ms |
| longest task after an edit, 419 lines | 665 ms | none over 50 ms |
| Run, 419 lines | 1800 ms | 899 ms |
| Run, 831 lines | 412 ms | 182 ms |
| refusals lost / gained | 0 | 0 |

## Gates

- [x] `node --test "site/test/*.test.mjs"`: 91 passed
- [x] Completion, signature help, hover, a guide page's editor, an endless loop and a too-deep program, in Chromium
- [ ] CI
