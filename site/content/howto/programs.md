---
title: "Example programs"
description: "Larger programs in the repository, sorted by topic."
group: "Projects"
order: 4
---

## In the repository {#repository}

The directory [examples](https://github.com/vyrn-lang/vyrn/tree/main/examples) contains more than 350 programs. Most of them test a single rule of the compiler. The ones below are complete programs. A link to one opens it in the playground, which has a button to its page on GitHub.

## Whole projects {#projects}

- [shelf](https://github.com/vyrn-lang/vyrn/tree/main/examples/shelf): a book shelf website in two languages, with RPC, OpenAPI and GraphQL generated from one module.
- [fullstack](https://github.com/vyrn-lang/vyrn/tree/main/examples/fullstack): a server and a browser client that share their types.

## Data structures {#data}

- [linkedlist](https://github.com/vyrn-lang/vyrn/blob/main/examples/linkedlist.vyrn) and [tree](https://github.com/vyrn-lang/vyrn/blob/main/examples/tree.vyrn): a list and a binary tree with handles from `std/collections/slots`.
- [sparseset](https://github.com/vyrn-lang/vyrn/blob/main/examples/sparseset.vyrn): a set of small numbers that is cleared in constant time.
- [unionfind](https://github.com/vyrn-lang/vyrn/blob/main/examples/unionfind.vyrn): groups of connected items.
- [ecs](https://github.com/vyrn-lang/vyrn/blob/main/examples/ecs.vyrn): a game world that stores each property in its own array.

## Languages and formats {#languages}

- [syntaxcalc](https://github.com/vyrn-lang/vyrn/blob/main/examples/syntaxcalc.vyrn): a small language with error messages, from a grammar file.
- [syntaxjson](https://github.com/vyrn-lang/vyrn/blob/main/examples/syntaxjson.vyrn): a JSON parser from a grammar file.
- [gendemo](https://github.com/vyrn-lang/vyrn/blob/main/examples/gendemo.vyrn): code generated at compile time.

## Speed {#speed}

These programs are from the Computer Language Benchmarks Game. [Benchmarks](/benchmarks.html) has their times.

- [nbody](https://github.com/vyrn-lang/vyrn/blob/main/examples/nbody.vyrn): the orbits of planets.
- [spectralnorm](https://github.com/vyrn-lang/vyrn/blob/main/examples/spectralnorm.vyrn): matrix arithmetic with floats.
- [mandelbrot](https://github.com/vyrn-lang/vyrn/blob/main/examples/mandelbrot.vyrn): the Mandelbrot set as an image.
- [fannkuch](https://github.com/vyrn-lang/vyrn/blob/main/examples/fannkuch.vyrn): all permutations of a short array.
- [knucleotide](https://github.com/vyrn-lang/vyrn/blob/main/examples/knucleotide.vyrn): counting with a map.
- [regexredux](https://github.com/vyrn-lang/vyrn/blob/main/examples/regexredux.vyrn): search and replace with regular expressions.
- [binarytrees](https://github.com/vyrn-lang/vyrn/blob/main/examples/binarytrees.vyrn): allocating and freeing many small trees.

## Proofs {#proofs}

- [bsearch](https://github.com/vyrn-lang/vyrn/blob/main/examples/bsearch.vyrn): a binary search without bounds checks at run time.
- [isort](https://github.com/vyrn-lang/vyrn/blob/main/examples/isort.vyrn): an insertion sort with a proof that its result is sorted.
