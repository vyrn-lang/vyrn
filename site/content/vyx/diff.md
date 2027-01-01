---
title: "Diff"
description: "The changes of one file or of a whole pull request, with coloured code and the changed words marked."
group: "Code and files"
order: 2
---

## Two texts {#texts}

`fileDiff` compares two versions of a file. In a line that changed, the words that differ have a stronger colour. Unchanged lines far from a change are folded.

[PriceChange](../../demos/PriceChange.vyx)

With `split`, the old text is on the left and the new one on the right.

[SideBySide](../../demos/SideBySide.vyx)

## A pull request {#patch}

A patch of several files is shown as a tree beside the changes:

[PullRequest](../../demos/PullRequest.vyx)

1. `let PATCH` The output of `git diff`, or the `.diff` file of a pull request.
2. `patchFiles(PATCH)` Splits it into files.

## Take a change back {#undo}

Set `undo` to a label, and each group of changed lines gets a button with it. Your script handles the click:

1. Read the number of the group from the button's `data-undo`.
2. Call `withoutHunk` of [std/text/diff](/docs/std/text/diff.html). It returns the new text without that group.

## Props {#props}

The slot `actions` places buttons at the right of the file's name.

[Diff](../../../std/codekit/Diff.vyx)

[Patch](../../../std/codekit/Patch.vyx)
