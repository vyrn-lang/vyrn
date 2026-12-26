---
title: "Tags input"
description: "A field for any number of short texts, each shown as a tag that the reader can remove."
group: "Forms"
order: 17
---

## Example {#example}

Type a word and press Enter. A list with commas can be pasted in one go.

[PostTags](../../demos/PostTags.vyx)

## Keyboard {#keyboard}

Enter, a comma or leaving the field turns what is typed into a tag. Backspace in an empty field goes to the last tag, and once more removes it. The arrow keys, Home and End move between the tags. A screen reader hears each tag that comes or goes.

## What the form sends {#form}

The form sends one text with a comma between two tags, and `tagsOf` in `std/components` reads it back. A tag holds no comma, and appears once. Where scripts are off, the field shows that text and the reader edits it.

## Props {#props}

There is no `required`, so your server checks that a tag was given.

[TagsInput](../../../std/uikit/TagsInput.vyx)

## Without styles {#base}

The same field for your own styles.

[TagsInput](../../../std/components/TagsInput.vyx)
