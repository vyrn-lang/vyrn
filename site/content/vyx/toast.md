---
title: "Toast"
description: "A short message in a corner of the window that a screen reader hears and that goes by itself."
group: "Status"
order: 7
---

## Example {#example}

The messages stand in one `<Toasts>`, near the end of the page. A button shows one by its id.

[DraftSaved](../../demos/DraftSaved.vyx)

## Show one from your code {#show}

After a form was sent, the server renders the message with `open`, and the page starts with it. A client program renders a `<Toast>` for each message it holds, also with `open`, and takes one out when its `@close` runs. A script of your own sets the `hidden` attribute of a message.

## Time and focus {#time}

A message never takes the focus. Its time stops while the pointer or the focus is on a message, or while the tab is in the background. F8 moves the focus to the messages, Escape closes one, and the focus then goes back to where it was.

`seconds` takes 5 or more, or 0 for a message that stays. Any other value does not compile, since a shorter one is gone before it is read. Use 0 for an error, and for a message that holds a link or a button.

## Without a script {#script}

A message rendered with `open` is shown and stays. The commands, the time and the voice need `vyrn-ui.js`.

## Props {#props}

A page has one `<Toasts>`, whose children are the messages.

[Toasts](../../../std/uikit/Toasts.vyx)

[Toast](../../../std/uikit/Toast.vyx)

## Without styles {#base}

The same two for your own styles. The slot `close` takes a button of your own.

[Toasts](../../../std/components/Toasts.vyx)

[Toast](../../../std/components/Toast.vyx)
