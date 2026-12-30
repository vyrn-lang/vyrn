---
title: "Sort and group records"
description: "Sort records by two fields, and add up a value for each group."
group: "Text and data"
order: 3
---

## Sort and group {#records}

[howsort](../../guide/howsort.vyrn)

1. `type Expensive` An order is a type. `Desc` reverses the order inside it, and `Then` uses its second order for equal elements.
2. `sums[p.city] ?? 0` The sum so far, or 0 for a new city.
3. `sort<Expensive>(all.copy())` `sort` takes the array and returns it sorted. The copy keeps `all` for the totals.
4. `totals(all).entries()` A map keeps its keys in the order they were added.

To sort by a single number, `all.sortBy(p -> p.amount)` is shorter. For a list without duplicates, use a [set](/guide/collections.html#sets).

## Long lists {#long}

The sort functions use merge sort. For a million elements, that is about 20 million comparisons. Equal elements keep their order.

`xs.includes(x)` searches the whole array on each call. If you test many values, put the elements into a set and use `has`.
