---
title: "Records, unions, match"
description: "A record is a shape. A union is a choice. `match` covers every case, and the compiler counts them."
group: "First steps"
order: 4
---

## Records {#records}

A record type lists fields. Compatibility is by shape: a value with more fields fits where fewer are wanted, with no cast and no base class. This is width subtyping, and it is the whole inheritance story.

Fields of a `mut` binding are assigned in place. A record that owns heap data — a `String` field, for example — is moved by an assignment, so `copy()` is how both sides keep a value.

[records](../../guide/records.vyrn)

## Unions {#unions}

A union joins records you declared: `type Shape = Circle | Rect | Point`. A value is exactly one of them, and the record's name says which, so there is no tag field to keep in step.

`match` must cover every case. Leave one out and the file does not compile. That is what makes a union safe to extend: add a case, and the compiler lists every place that has to answer for it.

[unions](../../guide/unions.vyrn)

## match expressions {#match}

`match` answers with a value, so a binding takes it directly and there is no mutable slot to fill in each arm.

`if let` reads one case when the others need no arm. `while let` does the same in a loop, and stops when the pattern stops matching.

[matching](../../guide/matching.vyrn)
