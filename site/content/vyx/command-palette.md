---
title: "Command palette"
description: "A dialog with a search over links and actions, opened by a button or by keys from anywhere on the page."
group: "Actions"
order: 9
---

## Example {#example}

Press the button or its keys, then type a part of a name.

[PageCommands](../../demos/PageCommands.vyx)

## Keyboard {#keyboard}

Focus starts in the search. Enter runs the first match, the arrow keys move through the matches, and Escape closes the dialog. A command that is chosen closes it too.

## Keys that open it {#shortcut}

The keys belong to the button, as `shortcut="Control+K Meta+K"`, and a screen reader says them. Each needs Control, Alt or Meta, or the page does not compile: a letter alone would fire while a reader types or speaks. On a keyboard without Latin letters the place of the key counts.

## What a command does {#commands}

A command with an `href` is a link. One with `command` and `target` acts on another element, such as a dialog it opens, and your program can bind `@click` to any of them.

## Props {#props}

The texts a reader meets are props, so a page in another language sets its own.

[CommandPalette](../../../std/uikit/CommandPalette.vyx)

[CommandGroup](../../../std/uikit/CommandGroup.vyx)

[CommandItem](../../../std/uikit/CommandItem.vyx)

## Without styles {#base}

The same palette for your own styles. The slot `close` takes a button of your own.

[CommandPalette](../../../std/components/CommandPalette.vyx)

[CommandGroup](../../../std/components/CommandGroup.vyx)

[CommandItem](../../../std/components/CommandItem.vyx)
