---
title: "Command palette"
description: "A dialog with a search over links and actions, opened with a button or a keyboard shortcut."
group: "Actions"
order: 9
---

## Example {#example}

[PageCommands](../../demos/PageCommands.vyx)

Click the button or press the keys shown on it, and type a part of a name.

## Keyboard {#keyboard}

| Key | Effect |
| --- | --- |
| Enter | runs the first match, or the selected one |
| up, down | move through the matches |
| Escape | closes the dialog |

The dialog also closes after a command was chosen.

## Keys that open it {#shortcut}

The `shortcut` of the button sets the keys. `Control+K Meta+K` works on all systems. A screen reader reads the keys with the name of the button.

A shortcut without Control, Alt or Meta is a compile error, because a single letter would open the dialog while the reader is typing.

On a keyboard without Latin letters, the shortcut is the key at the same position.

## What a command does {#commands}

| Attribute | The command |
| --- | --- |
| `href` | opens a page |
| `command` and `target` | acts on another element, for example opens a dialog |
| `@click` | calls a function of your client program |

## Props {#props}

All texts of the component are props and can be translated.

[CommandPalette](../../../std/uikit/CommandPalette.vyx)

[CommandGroup](../../../std/uikit/CommandGroup.vyx)

[CommandItem](../../../std/uikit/CommandItem.vyx)

## Without styles {#base}

In the unstyled version, the slot `close` replaces the close button.

[CommandPalette](../../../std/components/CommandPalette.vyx)

[CommandGroup](../../../std/components/CommandGroup.vyx)

[CommandItem](../../../std/components/CommandItem.vyx)
