---
title: "Dialog"
description: "A window over the page that holds focus until the reader closes it, opened by a button and with no script of its own."
group: "Actions"
order: 4
---

## Example {#example}

The button names the dialog by its id.

[DeleteDialog](../../demos/DeleteDialog.vyx)

## What the browser does {#native}

The dialog is a `<dialog>` opened as a modal. The browser keeps focus inside it, makes the page behind it inert, closes it on Escape and gives focus back to the button. Nothing is written on `<body>`, so no scroll lock can stay behind.

## Props {#props}

The heading of a dialog is its accessible name, so `label` is required.

[Dialog](../../../std/uikit/Dialog.vyx)

[DialogButton](../../../std/uikit/DialogButton.vyx)

## Without styles {#base}

The same dialog for your own styles. The slot `close` takes a button of your own in place of the one it writes.

[Dialog](../../../std/components/Dialog.vyx)

[DialogButton](../../../std/components/DialogButton.vyx)
