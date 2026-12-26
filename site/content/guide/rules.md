---
title: "Rules the compiler proves"
description: "Write what must hold with `where`. The compiler proves it and drops the check, keeps the check, or refuses the program, and tells you which."
group: "Proofs"
order: 1
---

## Clauses {#clauses}

A `where` on a parameter says what the caller must give. A `where` after the result type says what the function gives back. `value` is the parameter or the result it stands on.

Inside the body, a parameter's rule is a known fact. That is why `get` below reads the array with no check.

[rules](../../guide/rules.vyrn)

## Proved, checked or refused {#verdicts}

- **Proved.** The compiler shows that the rule holds. No check runs.
- **Checked.** The compiler cannot show it. The rule stays as a check at run time, and a value that breaks it stops the program.
- **Refused.** A constant breaks the rule, or no check could test the rule at run time, or the module demands proofs.

So a program that compiles may still hold rules that nothing proved. `vyrn why --cost` names each check that stays, and what would remove it:

```console
$ vyrn why --cost site/guide/rules.vyrn
...
fn peek(xs: Array<Int64>, i: Int64) -> Int64
   11           index check: it needs `i >= 0`, and `i` is a parameter, so the function cannot know what its callers pass; add `where value >= 0` to `i`, and each call checks it where the caller cannot show it
...
summary: allocating rows 5 (0 in loops), growing rows 0 (0 in loops), copies 0 (0 in loops), checks kept 1 (0 in loops), checks proved 6 (0 in loops)
...
```

The editor shows the same at the end of the line. [A proved module](/guide/proved.html) turns every kept check into an error.
