---
title: "Props, slots and events"
description: "Typed values, content and event handlers that a component takes from its caller."
group: "Writing components"
order: 3
---

## Props {#props}

[Hint](../../demos/Hint.vyx)

1. `title: String` Each line has a name and a type.
2. `/// Runs when` The editor shows this comment.
3. `onClose: fn()` A prop with a default after `=` is optional.
4. `<slot/>` The content of the tag goes here.
5. `<slot name="end">` A second place, with a button as its default.

The caller writes props as attributes:

| In the tag | The value |
| --- | --- |
| `title="Keep a copy"` | the text |
| `:title="heading"` | the value of an expression |
| `disabled` | `true` |

Unknown props and values of the wrong type are compile errors.

## Slots {#slots}

The caller fills a slot with a name by `slot="…"` on an element. The rest of the content goes to `<slot/>`:

[BackupHint](../../demos/BackupHint.vyx)

1. `<p>The key` Goes to `<slot/>`.
2. `slot="end"` Replaces the button that is the default of this slot.

## Events {#events}

A prop whose name starts with `on` and whose type is a function is an event. The component calls the function, and the caller provides it with `@`:

```vyx
<Hint title="Keep a copy" @close="dismiss()">..</Hint>
<Stepper label="Guests" @change="setGuests(event)"/>
```

`event` is the argument passed by the component. On an ordinary HTML element, it is the event of the browser, with fields such as `event.key`.

## Attributes of the root {#rest}

These attributes are added to the root element of the component, which does not have to declare them:

- `class`
- names with a hyphen, such as `aria-label`
- events that the component does not declare
