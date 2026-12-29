---
title: "Props, slots and events"
description: "Typed values, content and event handlers that a component takes from its caller."
group: "Writing components"
order: 3
---

## Props {#props}

[Hint](../../demos/Hint.vyx)

Each line of the `props` block has a name and a type. A prop with a default after `=` is optional. A `///` comment above a prop is shown by the editor.

In a tag, `title="Keep a copy"` passes text and `:title="heading"` passes the value of an expression. A name without a value passes `true`. Unknown props and values of the wrong type are compile errors.

## Slots {#slots}

The content of a tag is placed at `<slot/>`. A component can have more places with names, such as `<slot name="end">`. The caller fills one with `slot="end"` on an element:

[BackupHint](../../demos/BackupHint.vyx)

Content written inside `<slot>..</slot>` in the component is the default for a slot that is not filled.

## Events {#events}

A prop whose name starts with `on` and whose type is a function is an event. The component calls the function, and the caller provides it with `@`:

```vyx
<Hint title="Keep a copy" @close="dismiss()">..</Hint>
<Stepper label="Guests" @change="setGuests(event)"/>
```

`event` is the argument passed by the component. On an ordinary element such as `<button @click="..">`, it is the event of the browser, with fields such as `event.key`.

## Attributes of the root {#rest}

`class`, attributes with a hyphen such as `aria-label`, and events that the component does not declare are added to its root element. `<Button class="wide">` works without a `class` prop in `Button`.
