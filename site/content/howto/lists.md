---
title: "Sort and group records"
description: "Sort records by two fields, and add up a value for each group."
group: "Text and data"
order: 3
---

## Sort and group {#records}

[howsort](../../guide/howsort.vyrn)

An order is a type. `Asc<Purchase, amount>` compares by `amount`, `Desc<..>` reverses an order, and `Then<A, B>` uses `B` for records that `A` calls equal. For a single number, `all.sortBy(p -> p.amount)` is shorter.

`totals` adds up the amounts of each city in a map. A map keeps its keys in the order they were added, and the cities are printed in the order of their first purchase. For a list without duplicates, use a [set](/guide/collections.html#sets).

## Long lists {#long}

`sort`, `sortBy` and `sortWith` use merge sort, which makes about `n log2 n` comparisons for `n` elements: 20 million for a million elements. Elements that compare as equal keep their order.

`xs.includes(x)` searches the whole array on each call. If you test many values, put the elements into a set and use `has`.
