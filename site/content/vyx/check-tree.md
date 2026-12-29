---
title: "Checkbox tree"
description: "Checkboxes in groups that open and close, with a box for each whole group."
group: "Forms"
order: 20
---

## Example {#example}

[ReportAreas](../../demos/ReportAreas.vyx)

The box of a group checks or clears all boxes in it. If some of them are checked, it is in the half-checked state.

## What the form sends {#form}

The form sends `name` once for each checked row. Groups are not sent. Without the script, the groups have no box, and the rows work as usual.

## Keyboard {#keyboard}

Tab moves through all boxes and groups. Space changes a box, and Enter opens or closes a group.

## Props {#props}

A row is a `CheckNode` from `std/components`, which can contain further rows.

[CheckTree](../../../std/uikit/CheckTree.vyx)

## Without styles {#base}

`<CheckRows>` renders the rows of one level.

[CheckTree](../../../std/components/CheckTree.vyx)

[CheckRows](../../../std/components/CheckRows.vyx)
