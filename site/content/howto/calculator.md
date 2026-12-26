---
title: "A calculator"
description: "Read a sum from text into a tree, and work it out. Three short modules."
group: "Projects"
order: 1
---

## The tree {#tree}

`1 + 2 * 3` is a sum whose right side is a product. A union that holds itself says so. An expression is a number, or a sign with an expression on each side.

[calctree](../../guide/calctree.vyrn)

`match` covers both cases, and each `?` hands a division by zero to the caller.

## The reader {#reader}

One function for each level: a sum is made of products, and a product of single values. That is why `2 * 3` is read first.

[calcread](../../guide/calcread.vyrn)

`modify Reader` lets every function move the same position on.

## The program {#program}

[calc](../../guide/calc.vyrn)

Give it lines on standard input:

```sh
echo "1 + 2 * 3" | vyrn run site/guide/calc.vyrn
```

`vyrn test` runs the two tests:

```console
$ vyrn test site/guide/calc.vyrn
test "products come before sums" ... ok
test "a mistake says where it is" ... ok

2 passed, 0 failed
```

## Go on {#more}

- Add `%`: one more sign in `product` and one more case in `apply`.
- Add a minus before a number, such as `-3`.
- Write the same grammar in one file with [std/syntax](/docs/std/syntax.html). [syntaxcalc](https://github.com/vyrn-lang/vyrn/blob/main/examples/syntaxcalc.vyrn) shows a larger one.
