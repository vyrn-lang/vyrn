---
title: "Theme button"
description: "A button that goes through the system theme, light and dark, and keeps the choice. It has no styles of its own."
group: "Navigation"
order: 6
---

## Example {#example}

It writes the choice to `data-theme` on `<html>`, which this page follows.

[ThemeSwitch](../../demos/ThemeSwitch.vyx)

## Avoid a flash {#flash}

Read the stored value in a script in `<head>`, before the first style sheet, and set `data-theme` there. A page that waits for the button shows the wrong theme first.

## Props {#props}

The button needs [vyrn-ui.js](/components/using.html#assets), and without it the button is hidden.

[ThemeButton](../../../std/components/ThemeButton.vyx)
