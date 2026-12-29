---
title: "Date picker"
description: "A date field with a calendar in the style of the page, and days that cannot be chosen."
group: "Forms"
order: 5
---

## Example {#example}

[DueDate](../../demos/DueDate.vyx)

The date can be typed or chosen in the calendar.

## Keyboard {#keyboard}

| Key | Effect |
| --- | --- |
| arrow keys | one day or one week |
| Home, End | start or end of the week |
| Page Up, Page Down | one month, with Shift one year |
| Enter | chooses the day and closes the calendar |

## Language {#language}

The names of days and months and the first day of the week follow the `lang` attribute of the page or of an element around the field. The text in the field is in the format of the browser.

## Without a script {#script}

The calendar needs `vyrn-ui.js`. Without it, the field opens the calendar of the browser, like a [date input](/vyx/date-and-time.html).

## Props {#props}

`min`, `max` and `taken` limit the dates. The browser checks them, and a request sent without a browser can contain any date. Check it on the server again.

[DatePicker](../../../std/uikit/DatePicker.vyx)
