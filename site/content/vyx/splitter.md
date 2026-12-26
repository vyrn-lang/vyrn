---
title: "Splitter"
description: "Two panes with a bar between them that the reader moves with the pointer or the arrow keys."
group: "Content"
order: 12
---

## Example {#example}

The slot `start` is the first pane, and the rest is the second.

[MailPanes](../../demos/MailPanes.vyx)

## Keyboard {#keyboard}

The arrow keys move the bar by a twentieth of the whole, and Home and End go to its bounds. A screen reader says the share of the first pane in percent.

## Sizes {#sizes}

`share` takes `1/4`, `1/3`, `1/2`, `2/3` and `3/4`, and any other does not compile. The styles hold these shares, so the panes stand right before a script runs. With `stacked`, the panes stand one over the other, and the splitter needs a height from your styles. A splitter inside a pane makes three.

## Props {#props}

`label` names the bar, so say what the first pane holds.

[Splitter](../../../std/uikit/Splitter.vyx)

## Without styles {#base}

The same panes for your own styles.

[Splitter](../../../std/components/Splitter.vyx)
