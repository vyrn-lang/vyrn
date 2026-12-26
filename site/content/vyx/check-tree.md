---
title: "Checkbox tree"
description: "Checkboxes in groups that open and close, where the box of a group checks all that is in it."
group: "Forms"
order: 20
---

## Example {#example}

The box of a group is half checked while some of its rows are.

[ReportAreas](../../demos/ReportAreas.vyx)

## What the form sends {#form}

The form sends `name` once for each row that is checked, and nothing for a group. Where scripts are off, a group has no box of its own, and its rows work as they are.

## Keyboard {#keyboard}

Every box and every group is a stop of the Tab key. Space checks a box, and Enter opens a group.

## Props {#props}

A row is a `CheckNode` of `std/components`, to any depth.

[CheckTree](../../../std/uikit/CheckTree.vyx)

## Without styles {#base}

The same tree for your own styles. `<CheckRows>` writes the rows of one level.

[CheckTree](../../../std/components/CheckTree.vyx)

[CheckRows](../../../std/components/CheckRows.vyx)
