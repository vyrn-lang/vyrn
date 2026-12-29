---
title: "Tabs"
description: "Several panes in one place of the page, of which one is visible."
group: "Content"
order: 1
---

## Example {#example}

[InstallTabs](../../demos/InstallTabs.vyx)

A tab and its pane have the same id.

## Keyboard {#keyboard}

Tab moves to the selected tab and then into its pane. The left and right arrow keys, Home and End select another tab.

## Without a script {#script}

Each tab is a link to its pane. CSS shows the pane whose id is in the address of the page, or the first pane. A link from another page can therefore open a certain tab.

## Props {#props}

`<Tabs>` renders the row of tabs from data. The panes are written in the template, one `<TabPane>` for each.

[Tabs](../../../std/uikit/Tabs.vyx)

[TabPane](../../../std/uikit/TabPane.vyx)

## Without styles {#base}

For your own CSS, use the same two components from `std/components`.

[Tabs](../../../std/components/Tabs.vyx)

[TabPane](../../../std/components/TabPane.vyx)
