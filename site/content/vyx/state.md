---
title: "State"
description: "Values that a component keeps between renders, and the events that change them."
group: "Writing components"
order: 4
---

## Declare it {#declare}

[Stepper](../../demos/Stepper.vyx)

1. `state { count: Int64 = start }` Each value has a type and an initial value, which can use the props.
2. `state: modify State` A function that changes the state takes it as `modify`.
3. `state.count == 0` The template reads the state.
4. `@click="add(state, -1` Assignments are allowed in event handlers. In any other place they are compile errors.

Each copy of the component on a page has its own state.

## Which copy is which {#copies}

A state belongs to the place of its component in the template and to the `:key` of each surrounding `v-for`. A row that moves within a list keeps its state. The state of a removed row is discarded.

The initial value follows the props until the first event changes the state of that copy.

## Where it runs {#where}

The server renders the page with the initial state. In the browser, the client program stores the state, and the view is rendered again after each event. [Views](/web/views.html) describes how the page is updated.

Between renders, the state is stored as JSON, and its types have to work with `toJson`. For a large table, store the number of the selected row in the state and the table itself in a module.
