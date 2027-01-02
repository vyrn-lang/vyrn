---
title: "A calculator"
description: "Parse a formula such as `1 + 2 * 3` into a tree and compute it."
group: "Projects"
order: 1
---

## The tree {#tree}

The formula `1 + 2 * 3` is an addition with a multiplication on its right side. The type follows that shape:

[calctree](../../guide/calctree.vyrn)

1. `export left: Expr` An operator has a formula on each side.
2. `eval(left)?, eval(right)?` Both sides are computed first. The `?` passes on a division by zero from anywhere in the tree.

## The reader {#reader}

There is one function for each level of the grammar, and each calls the function of the level that binds tighter:

[calcread](../../guide/calcread.vyrn)

1. `r: modify Reader` All functions share one reader. Each continues where the last one stopped.
2. `left = Op(sign, left, product(r)?)` The right side of a `+` is a whole product. In `1 + 2 * 3`, the `2 * 3` is read here.
3. `left = Op(sign, left, single(r)?)` The right side of a `*` is a single value.
4. `let inner = sum(r)?` Brackets start again at the first level.
5. `text.byteLength > 1000` Each bracket is a call inside a call, and the stack has an end. The limit makes a long row of brackets an error, which a reader of text from others needs.
6. `Err("unexpected` Text after the end of the formula is an error.

## The program {#program}

[calc](../../guide/calc.vyrn)

It reads formulas from standard input, one on each line:

```sh
echo "1 + 2 * 3" | vyrn run site/guide/calc.vyrn
```

The tests cover precedence, brackets and four errors:

```console
$ vyrn test site/guide/calc.vyrn
test "products come before sums" ... ok
test "a mistake says where it is" ... ok

2 passed, 0 failed
```

## Go on {#more}

- Add `%`. It needs one more operator in `product` and one more case in `apply`.
- Add negative numbers such as `-3` in `single`.
- Write the grammar as a grammar file with [std/generator/syntax](/docs/std/generator/syntax.html), as [syntaxcalc](https://github.com/vyrn-lang/vyrn/blob/main/examples/syntaxcalc.vyrn) does for a larger language.
