---
title: "Date and time input"
description: "Fields for a date and for a time, with the calendar of the browser."
group: "Forms"
order: 4
---

## Example {#example}

[Booking](../../demos/Booking.vyx)

The browser displays the date in the format of the reader's language. The form sends `2026-12-31` and `09:30`.

## Props {#props}

`value`, `min` and `max` are dates as `YYYY-MM-DD` and times as `HH:MM`. Another format, such as `31.12.2026`, is a compile error. For a calendar in the style of your page, use a [date picker](/vyx/date-picker.html).

[DateInput](../../../std/uikit/DateInput.vyx)

[TimeInput](../../../std/uikit/TimeInput.vyx)
