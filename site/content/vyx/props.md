---
title: "Props, slots and events"
description: "What a component takes from its caller: typed values, content in named places, and functions to call when something happens."
group: "Writing components"
order: 3
---

## Props {#props}

Each line of the `props` block is a name and a type. One with a value after `=` may be left out of a tag, and any other is required. A `///` line above a prop says what it is, and the editor shows it.

[Hint](../../demos/Hint.vyx)

A tag passes text as `title="Keep a copy"`, an expression as `:title="heading"`, and `true` as a bare name. A prop the component does not have is refused, and so is a value of another type.

## Slots {#slots}

`<slot/>` is where the content of the tag goes. `<slot name="end">` is a second place, which an element fills with `slot="end"`. What stands inside the slot is shown when the caller fills nothing.

[BackupHint](../../demos/BackupHint.vyx)

## Events {#events}

A prop named `on` and a name is an event. The component calls it as a function, and the caller writes code after `@`:

```html
<Hint title="Keep a copy" @close="dismiss()">..</Hint>
<Stepper label="Guests" @change="setGuests(event)"/>
```

When the function takes a value, the code reads it as `event`. An `@click` on a plain element works the same way, and there `event` is what the browser reported, such as `event.key` for a key.

## Attributes of the root {#rest}

`class`, an attribute with a hyphen such as `aria-label`, and an event the component does not declare go to its root element. So a caller can place a component without a prop for it.
