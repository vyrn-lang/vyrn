---
title: "Date range"
description: "Two date fields and one calendar for a first and a last day, such as a stay."
group: "Forms"
order: 6
---

## Example {#example}

The first pick is the first day, the second is the last. A range cannot hold a day that is taken: a pick beyond one starts a new range.

[TripDates](../../demos/TripDates.vyx)

## What the form sends {#form}

A range named `trip` is sent as `trip-start` and `trip-end`. The browser holds the form back when the range ends before it starts or holds a taken day.

## Props {#props}

The keys and the language are those of the [date picker](/vyx/date-picker.html).

[DateRange](../../../std/uikit/DateRange.vyx)

## A calendar that is always open {#calendar}

`<Calendar>` fills the date fields whose ids it takes, wherever they stand.

[DeliveryDay](../../demos/DeliveryDay.vyx)

[Calendar](../../../std/uikit/Calendar.vyx)

## Without styles {#base}

The same calendar for your own styles. The script writes a `<header>` with two buttons and an `<h2>`, and a `<table>`. A day in the range has `aria-selected="true"`, its first and last have `data-edge`, and one that cannot be picked has `aria-disabled="true"`.

[Calendar](../../../std/components/Calendar.vyx)
