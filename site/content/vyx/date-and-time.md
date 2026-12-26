---
title: "Date and time input"
description: "Fields for a date and for a time of day, with the calendar and the format of the reader's own browser."
group: "Forms"
order: 4
---

## Example {#example}

The reader sees the format of their language. The form sends `2026-12-31` and `09:30`.

[Booking](../../demos/Booking.vyx)

## Props {#props}

The calendar is the browser's own. For one in your styles, take a [date picker](/vyx/date-picker.html). `value`, `min` and `max` take a date as `YYYY-MM-DD` and a time as `HH:MM`. Any other text, such as `31.12.2026`, does not compile.

[DateInput](../../../std/uikit/DateInput.vyx)

[TimeInput](../../../std/uikit/TimeInput.vyx)
