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

`shortcut="Control+K Meta+K"` on the button sets the keys. A screen reader reads them with the name of the button. Each shortcut has to contain Control, Alt or Meta. A single letter is a compile error, because it would open the dialog while the reader is typing.

On a keyboard without Latin letters, the shortcut is the key at the same position.

## What a command does {#commands}

A command with `href` is a link. With `command` and `target`, it acts on another element, for example to open a dialog. A client program can handle `@click`.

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
