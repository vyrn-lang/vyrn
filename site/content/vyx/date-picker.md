---
title: "Date picker"
description: "A date field with a calendar in your own styles, for one day, with days that cannot be picked."
group: "Forms"
order: 5
---

## Example {#example}

The reader types the date or opens the calendar.

[DueDate](../../demos/DueDate.vyx)

## Keyboard {#keyboard}

The arrow keys move by a day and by a week, and Home and End go to the ends of the week. Page Up and Page Down move by a month, with Shift by a year. Enter picks the day and closes the calendar.

## Language {#language}

The `lang` of the page, or of an element around the field, sets the names of the days and months and the first day of the week. The field itself keeps the format of the reader's browser.

## Without a script {#script}

The calendar needs `vyrn-ui.js`. With scripts off, the field has the calendar of the browser, as a [date input](/vyx/date-and-time.html) does.

## Props {#props}

`min`, `max` and `taken` bound what can be picked and typed. Your server checks the date too, since a form can be sent without a browser.

[DatePicker](../../../std/uikit/DatePicker.vyx)
