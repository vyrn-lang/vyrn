---
title: "Code block"
description: "Code with the name of its file and a button that copies it. It has no styles of its own."
group: "Content"
order: 7
---

## Example {#example}

The button copies the text of the block and says so to a screen reader.

[HelloCode](../../demos/HelloCode.vyx)

## Props {#props}

The slot `actions` takes other buttons in place of the copy button. [vyrn-ui.js](/components/using.html#assets) does the copying, and without it the button is hidden.

[CodeBlock](../../../std/components/CodeBlock.vyx)

[CopyButton](../../../std/components/CopyButton.vyx)
