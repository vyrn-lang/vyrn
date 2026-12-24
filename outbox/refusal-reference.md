kind: pr
head: refusal-reference
title: Generate a reference of every compiler refusal

`docs/refusals.md` is a new page that lists each rule the compiler refuses a program by: its name, its sentence, its fixes and the simplest test program that shows it. A test writes it from the rules table (`rules.rs`), so nobody keeps a list by hand. The editor now sends the rule's name as the diagnostic's code.

**First commit, the refactor behind it.** The typed judgment turned its rule into a string too early, so 80 rules reached the editor and the tests without a name. Each refusal now keeps its rule until it is printed, and so do the extra `fix:` lines. The sentence for a literal that does not fit moves into the table, and two rows no code used (`IntUnsized`, `FloatUnsized`) are deleted.

**Numbers**
- 643 rules, 494 with an example. The other 149 are stated by no program under `compiler/vyrn-cli/tests/`.
- No stderr in the refusal corpus moves.
- `refusaldoc` takes 30 s on 4 threads and joins the corpus judgments job.

**Tested locally:** the workspace suite (2,075 of 2,081 pass; the six failures are native-build tests, and this container has no `wasm2c`), the LSP suite, `syntaxgate`, `refusaldoc` and the censuses.
