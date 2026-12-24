kind: pr
number: 528
title: Generate the refusal and tactic references

`docs/refusals.md` is a new page that lists each rule the compiler refuses a program by: its name, its sentence, its fixes and the simplest test program that shows it. A test writes it from the rules table (`rules.rs`), so nobody keeps a list by hand. The editor now sends the rule's name as the diagnostic's code.

**First commit, the refactor behind it.** The typed judgment turned its rule into a string too early, so 80 rules reached the editor and the tests without a name. Each refusal now keeps its rule until it is printed, and so do the extra `fix:` lines. The sentence for a literal that does not fit moves into the table, and two rows no code used (`IntUnsized`, `FloatUnsized`) are deleted.

**Third commit, the tactics.** `docs/tactics.md` says what each of the 12 tactics does and links examples that use it. A table (`tactics.rs`) holds the text, and the editor shows it above the goal when you hover the word that opens a tactic in a theorem.

**Numbers**
- 643 rules, 494 with an example. The other 149 are stated by no program under `compiler/vyrn-cli/tests/`.
- No stderr in the refusal corpus moves.
- `refusaldoc` takes 30 s on 4 threads and joins the corpus judgments job.

**Tested locally:** before the third commit joined, the workspace suite passed on each half apart from six native-build tests that need `wasm2c`, which this container lacks. With all three commits: the LSP suite, and the `check`, `refusals`, `proved`, `given`, `recheck`, `kernel`, `canon`, `fnverdicts`, `whyproofs`, `syntaxgate`, `refusaldoc` and census suites, apart from one refusal test that needs `wasm2c`.
