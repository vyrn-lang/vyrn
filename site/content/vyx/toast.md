---
title: "Toast"
description: "A short message in a corner of the window that disappears after a few seconds and is read by screen readers."
group: "Status"
order: 7
---

## Example {#example}

A page has one `<Toasts>` near its end, with the messages inside. A button shows a message by its id.

[DraftSaved](../../demos/DraftSaved.vyx)

## Show one from your code {#show}

- On the server, for example after a form was sent, render the `<Toast>` with `open`. It is visible when the page loads.
- In a client program, render one `<Toast>` with `open` for each message in your data, and remove the message in `@close`.
- In a script of your own, change the `hidden` attribute.

## Time and focus {#time}

`seconds` is at least 5. A shorter time is a compile error, because a slow reader could not finish the message. 0 keeps the message until it is closed. Use 0 for errors, and for messages with a link or a button.

The time stops while the pointer or the focus is on the message, and while the browser tab is in the background.

A new message does not take the focus. F8 moves the focus to the messages. Escape closes one and returns the focus to its previous place.

## Without a script {#script}

A message rendered with `open` is displayed and does not disappear. Showing a message with a button, the timer and the announcement need `vyrn-ui.js`.

## Props {#props}

The props of `Toasts` are for the place where the messages appear, and those of `Toast` for one message.

[Toasts](../../../std/uikit/Toasts.vyx)

[Toast](../../../std/uikit/Toast.vyx)

## Without styles {#base}

In the unstyled version, the slot `close` replaces the close button.

[Toasts](../../../std/components/Toasts.vyx)

[Toast](../../../std/components/Toast.vyx)
