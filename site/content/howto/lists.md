---
title: "Sort and group records"
description: "Sort records by two fields, and add up a value for each group."
group: "Text and data"
order: 3
---

## Sort, group, and keep one of each {#records}

[howsort](../../guide/howsort.vyrn)

An order is a type. `Asc<Purchase, amount>` compares by `amount`, `Desc<..>` reverses an order, and `Then<A, B>` uses `B` for records that `A` calls equal. For a single number, `all.sortBy(p -> p.amount)` is shorter.

`totals` adds up the amounts of each city in a map. A map keeps its keys in the order they were added, and the cities are printed in the order of their first purchase. The keys of a map are also a list without duplicates.

## Long lists {#long}

`sort`, `sortBy` and `sortWith` use insertion sort. Ten times as many elements take about a hundred times as long.

`xs.includes(x)` searches the whole array on each call. If you test many values, put the elements into a map and use `has`.
