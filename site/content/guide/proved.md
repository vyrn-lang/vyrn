---
title: "A proved module"
description: "Turn every run-time check of a module into a compile error, and see what a proof rests on."
group: "Proofs"
order: 6
---

## Demand the proofs {#proved}

The `proved` key of `vyrn.json` lists modules in which no check may stay at run time:

```json
{ "main": "main.vyrn", "proved": ["core/**", "scan.vyrn"] }
```

A check without a proof is then an error, which names the missing rule:

```console
$ vyrn check site/refused/proved/get.vyrn
site/refused/proved/get.vyrn:2:0: the index check stays at run time, and this module is in `proved` (vyrn.json): it needs `i >= 0`, and `i` is a parameter, so the function cannot know what its callers pass; add `where value >= 0` to `i`, and each call checks it where the caller cannot show it
```

Calls from other modules are allowed without a proof. The condition of the parameter is tested at such a call.

The promises of exported functions are recorded in `vyrn.lock`. A change that weakens one is an error until you run `vyrn laws accept`.

## What a proof means {#meaning}

The tactics produce a proof, and a separate small program, the kernel, checks each step of it. The kernel implements the type theory of Lean 4. In the CI of Vyrn, the exported theorems are checked a second time by a checker that ships with Lean and shares no code with Vyrn.

A proof depends on these parts being correct:

- The kernel, and the translation from Vyrn source to claims and to machine code.
- One axiom, which says that two claims that imply each other are equal. `vyrn why --axioms` shows whether a theorem uses it.
- The stated behaviour of built-in functions, for example that `push` makes an array longer by one. `vyrn why --postulates` lists these statements.

```console
$ vyrn why --axioms oddSumSquare site/guide/firsttheorem.vyrn
site/guide/firsttheorem.vyrn
theorem oddSumSquare rests on: std.logic.extensional
```

## What a proof leaves out {#limits}

A proof is about the claim as it is written. A claim that does not say what you meant can still be proved, so review the `where` before the proof.

Three things are outside all claims: running out of memory or stack, the behaviour of files, the network and the clock, and how long the program takes.
