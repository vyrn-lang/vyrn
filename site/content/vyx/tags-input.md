---
title: "Tags input"
description: "A field for several short texts, each displayed as a tag that can be removed."
group: "Forms"
order: 17
---

## Example {#example}

[PostTags](../../demos/PostTags.vyx)

Type a word and press Enter. Pasted text with commas is split into several tags.

## Keyboard {#keyboard}

| Key | Effect |
| --- | --- |
| Enter, comma | adds the typed text as a tag |
| Backspace in an empty field | selects the last tag, and removes it when pressed again |
| arrow keys, Home, End | move between the tags |

Leaving the field also adds the typed text. A screen reader reads each tag that is added or removed.

## What the form sends {#form}

The form sends one text with commas between the tags. `tagsOf` from `std/components` splits it on the server. A tag cannot contain a comma, and each tag occurs once. Without the script, the reader edits this text in an ordinary field.

## Props {#props}

There is no `required`. The server has to check that a tag was given.

[TagsInput](../../../std/uikit/TagsInput.vyx)

## Without styles {#base}

For your own CSS, use `TagsInput` from `std/components`.

[TagsInput](../../../std/components/TagsInput.vyx)
