---
title: "State"
description: "What one copy of a component remembers between renders, and the functions that change it."
group: "Writing components"
order: 4
---

## Declare it {#declare}

The `state` block gives each value a type and a start, which can use the props. Every copy of the component on the page has its own.

[Stepper](../../demos/Stepper.vyx)

The template reads `state.count`. Only the code of an event may change it, by itself or through a function that takes `state: modify State`. A write anywhere else is refused.

## Which copy is which {#copies}

A copy is known by its place in the template and by the `:key` of each `v-for` around it. A row that moves in a list keeps its state, and loses it if the row is removed. A start value follows the prop until an event changes that copy.

## Where it runs {#where}

The server renders the first state, so the page is complete before a script runs. In the browser, the client program holds the state and renders the view again after each event. [Views](/web/views.html) shows how the page is updated.

State is kept as JSON between renders, so its type must be one that `toJson` takes. Keep a large table in a module and only its row number in the state.
