---
title: "Splitter"
description: "Two panes with a bar between them that can be moved."
group: "Content"
order: 12
---

## Example {#example}

[MailPanes](../../demos/MailPanes.vyx)

The slot `start` is the first pane, and the rest of the content is the second.

## Keyboard {#keyboard}

The arrow keys move the bar by 5% of the width. Home and End move it to its limits. A screen reader reads the size of the first pane in percent.

## Sizes {#sizes}

`share` is the size of the first pane at the start: `1/4`, `1/3`, `1/2`, `2/3` or `3/4`. Another value is a compile error. These sizes are part of the stylesheet, and the panes have the right size before the script has loaded.

With `stacked`, the panes are above each other, and the splitter needs a height from your styles. For three panes, put a splitter into a pane.

## Props {#props}

`label` is the name of the bar for a screen reader. Describe the first pane.

[Splitter](../../../std/uikit/Splitter.vyx)

## Without styles {#base}

For your own CSS, use `Splitter` from `std/components`.

[Splitter](../../../std/components/Splitter.vyx)
