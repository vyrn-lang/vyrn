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

`patchFiles` reads the output of `git diff`, or the `.diff` file of a pull request. `<Patch>` shows its files as a tree beside their changes.

[PullRequest](../../demos/PullRequest.vyx)

## Take a change back {#undo}

`undo` is the label of a button at each group of changed lines. The button has the number of its group in `data-undo`, and your script handles the click. `withoutHunk` of [std/textdiff](/docs/std/textdiff.html) returns the new text without that group.

## Props {#props}

The slot `actions` places buttons at the right of the file's name.

[Diff](../../../std/codekit/Diff.vyx)

[Patch](../../../std/codekit/Patch.vyx)
