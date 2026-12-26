---
title: "Sort and group records"
description: "Order a list by two fields, add up each group, and drop what appears twice."
group: "Text and data"
order: 3
---

## Sort, group, and keep one of each {#records}

[howsort](../../guide/howsort.vyrn)

- An order is a type. `Desc<Asc<Purchase, amount>>` puts the largest amount first, and `Then` adds the order for equal ones.
- For one number, `sortBy(s -> s.amount)` is shorter.
- A map keeps its keys in the order they came, so the cities stay in the order of the sales.

## Long lists {#long}

Every sort in the standard library is an insertion sort today. A list of ten times the length takes about a hundred times as long. `includes` reads the whole list on each call, so for many items keep them in a map and ask `has`.
