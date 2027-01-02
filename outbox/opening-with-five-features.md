kind: pr
head: opening-with-five-features
base: main
title: feat(site): the main page and the README open with five features and one program

## What changed

The heading "A systems language with the expressiveness of TypeScript" showed nothing of the language.

- The main page opens with a program of 27 lines, `site/home/bills.vyrn`, and the names of the five features it uses: types with rules, proofs at compile time, no garbage collector, one function for CPU and GPU, and your own language in the code. A name marks its lines in the program and leads to its group below. The choice works without JavaScript.
- The names and their lines stand in `site/home.von`. The page title is "Vyrn, a systems language". The link previews and the site's description name the same five features, and a test compares them.
- The README opens with the same names and program, and with four changes that the compiler refuses.
- The README follows the language again: `vyrn build --quick` needs no clang, the tools have a debugger, a profiler and a prompt, and CI tests Linux, macOS and Windows.
- The slider of the old opening, its refused program and its styles are deleted.

## Numbers

- Height of the opening: 715 pixels at a width of 1280, and 930 at 393, where the old one had 916. It does not change with the choice.
- `home.css` has 21,011 bytes (4,595 gzipped). Its ceiling goes from 19,100 (4,300) to 21,100 (4,700).
- Recorded results: one program more in `canon`, 18 rows more in `fn-verdicts`. No row of another program moved.

## Gates

- `vyrn test site/export.vyrn`: 26 pass. `site/app/home.vyrn`: 6 pass.
- `node --test "site/test/*.test.mjs"`: 171 pass, two of them new. They compare the README with the page.
- `canon`, `fnverdicts`, `refusaldoc`, `pagesays`, `check` and the parser's record: 15 pass.
- Every example that the README links passes `vyrn check`.
- Not tried: the program on a GPU, because this machine has none, and the page on a real phone. An emulated one showed the marks and the links.
