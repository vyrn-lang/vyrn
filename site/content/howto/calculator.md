---
title: "A calculator"
description: "Parse a formula such as `1 + 2 * 3` into a tree and compute it."
group: "Projects"
order: 1
---

## The tree {#tree}

The formula `1 + 2 * 3` is an addition whose right side is a multiplication. An `Expr` is a number, or an operator with an `Expr` on each side:

[calctree](../../guide/calctree.vyrn)

`eval` computes both sides and then applies the operator. A division by zero anywhere in the tree is returned through the `?`.

## The reader {#reader}

[calcread](../../guide/calcread.vyrn)

There is one function for each level of the grammar. `sum` calls `product` for each of its parts, and `product` calls `single`. By the time `sum` sees a `+`, the `2 * 3` next to it has already been read as one `Expr`. This is what gives `*` its precedence.

All functions share one `Reader` through `modify`, and each continues at the position where the last one stopped.

## The program {#program}

[calc](../../guide/calc.vyrn)

It reads formulas from standard input, one on each line:

```sh
echo "1 + 2 * 3" | vyrn run site/guide/calc.vyrn
```

The tests cover precedence, brackets and two errors:

```console
$ vyrn test site/guide/calc.vyrn
test "products come before sums" ... ok
test "a mistake says where it is" ... ok

2 passed, 0 failed
```

## Go on {#more}

- Add `%`. It needs one more operator in `product` and one more case in `apply`.
- Add negative numbers such as `-3` in `single`.
- Write the grammar as a grammar file with [std/syntax](/docs/std/syntax.html), as [syntaxcalc](https://github.com/vyrn-lang/vyrn/blob/main/examples/syntaxcalc.vyrn) does for a larger language.
