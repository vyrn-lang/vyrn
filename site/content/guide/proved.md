---
title: "A proved module"
description: "Make the compiler refuse every check it cannot remove, then read exactly what a proof rests on and what it does not cover."
group: "Proofs"
order: 6
---

## Demand the proofs {#proved}

`vyrn.json` names the modules in which every check must be proved:

```json
{ "main": "main.vyrn", "proved": ["core/**", "scan.vyrn"] }
```

A check that would stay at run time is now an error, with the rule to add:

```console
$ vyrn check site/refused/proved/get.vyrn
site/refused/proved/get.vyrn:2:0: the index check stays at run time, and this module is in `proved` (vyrn.json): it needs `i >= 0`, and `i` is a parameter, so the function cannot know what its callers pass; add `where value >= 0` to `i`, and each call checks it where the caller cannot show it
```

A parameter's rule is the border of the module. A caller inside must prove it. A caller outside may prove it too, and otherwise its call keeps the check.

Callers rely on the rules you export, so `vyrn.lock` records them. A change that promises less is refused until you run `vyrn laws accept`.

## What a proof means {#meaning}

Tactics search for a proof, and nothing trusts them. A small kernel checks the proof they find, in the type theory of Lean 4. In CI, a second checker that ships with Lean and shares no code with Vyrn checks the theorems again.

What is left to trust:

- The kernel, and the compiler that turns the source into a claim and into code.
- One axiom: two claims that follow from each other are equal. `vyrn why --axioms` says whether a theorem uses it.
- What the built-in functions promise, such as that `push` adds one element. `vyrn why --postulates` lists these.

```console
$ vyrn why --axioms oddSumSquare site/guide/firsttheorem.vyrn
site/guide/firsttheorem.vyrn
theorem oddSumSquare rests on: std.logic.extensional
```

## What a proof leaves out {#limits}

A proof covers what you stated, and nothing else. A wrong claim can have a correct proof, so read the claim first.

No proof covers these:

- Memory that runs out, or a stack that does.
- What the host does: files, the network, the clock.
- How long the program takes.
