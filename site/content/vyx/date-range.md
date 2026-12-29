---
title: "Date range"
description: "Two date fields with one calendar, for a first and a last day."
group: "Forms"
order: 6
---

## Example {#example}

[TripDates](../../demos/TripDates.vyx)

The first click sets the first day, and the second click sets the last day. If a day that is taken lies between them, the second click starts a new range.

## What the form sends {#form}

A range is sent as two fields. In the example, they are `trip-start` and `trip-end`.

The browser does not send the form if the end is before the start, or if the range contains a taken day.

## Props {#props}

Keyboard and language work as in the [date picker](/vyx/date-picker.html).

[DateRange](../../../std/uikit/DateRange.vyx)

## A calendar that is always open {#calendar}

`<Calendar>` is the calendar without fields. It fills the date fields whose ids it is given, which can be anywhere on the page.

[DeliveryDay](../../demos/DeliveryDay.vyx)

[Calendar](../../../std/uikit/Calendar.vyx)

## Without styles {#base}

The script renders a header with two buttons and a heading, and a table of days. For your styles, days have these attributes:

- `aria-selected="true"` on days in the range
- `data-edge` on the first and the last day
- `aria-disabled="true"` on days that cannot be chosen

[Calendar](../../../std/components/Calendar.vyx)
