---
title: "Dialog"
description: "A modal window that is opened by a button and closed with Escape or a button."
group: "Actions"
order: 5
---

## Example {#example}

`DialogButton` opens the dialog with the id in its `dialog` prop. No event handler is needed.

[DeleteDialog](../../demos/DeleteDialog.vyx)

## What the browser does {#native}

The component is a `<dialog>` element, opened as a modal. The browser keeps the focus inside, blocks clicks on the page behind it, closes it on Escape and returns the focus to the button.

## Props {#props}

`label` is the heading of the dialog and its name for a screen reader. It is required.

[Dialog](../../../std/uikit/Dialog.vyx)

[DialogButton](../../../std/uikit/DialogButton.vyx)

## Without styles {#base}

In the unstyled version, the slot `close` replaces the close button.

[Dialog](../../../std/components/Dialog.vyx)

[DialogButton](../../../std/components/DialogButton.vyx)
