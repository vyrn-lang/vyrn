---
title: "Theme button"
description: "A button that switches between the system theme, light and dark. The component has no styles."
group: "Navigation"
order: 6
---

## Example {#example}

[ThemeSwitch](../../demos/ThemeSwitch.vyx)

The button sets `data-theme` on `<html>` and stores the choice. This page uses the same attribute.

## Avoid a flash {#flash}

Read the stored choice in a script in `<head>`, before the first stylesheet, and set `data-theme` there. If this happens later, the page is first displayed in the wrong theme.

## Props {#props}

The button needs [vyrn-ui.js](/vyx/using.html#assets) and is hidden without it.

[ThemeButton](../../../std/components/ThemeButton.vyx)
