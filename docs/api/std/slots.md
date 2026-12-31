# std/slots

A generational slab over `Array`, in Vyrn.

A `Handle<T>` is a plain value: a slot, the generation live when it was
issued, and the identity of the container that issued it. It owns no heap, so
it copies freely and is never released.

```vyrn
import { Slots, newSlots, insert, remove, get } from "std/slots"

type Person = { name: String }

fn rename() -> Option<Person> {
    let mut people: Slots<Person> = newSlots()
    let h = insert(people, Person { name: "ada" })
    people[h].name = "lovelace"  // stops the program if `h` is dead, as `a[i]` does out of bounds
    if let Some(p) = get(people, h) {
        print(p.name)
    }
    return remove(people, h)  // every copy of `h` is dead from here
}
```

A handle from another container of the same element type is dead, not
plausible: every container takes an identity and every handle carries it.
`remove` hands the payload back and moves the last live element into its
place, so iteration order is not insertion order; iterate `handles` if the
order matters.

## Handle

```vyrn
type Handle<T> = { slot: Int64, gen: Int64, owner: Int64 }
```

A handle into a `Slots<T>`. `T` only brands it, so the compiler refuses a
`Handle<Order>` in place of a `Handle<Person>`.

## Slots

```vyrn
type Slots<T> = { vals: Array<T>, gens: Array<Int64>, dense: Array<Int64>, denseAt: Array<Int64>, free: Int64, owner: Int64 }
```

A generational slab.

`gens` is indexed by slot. `dense` orders every slot, the live ones in
iteration order and then the last `free`, the most recently freed first.
`denseAt` maps a slot back to its position. `vals` holds the live payloads
at their positions, so `remove` is O(1) and moves a payload out, and
iteration reads `vals` in order.

## newSlots

```vyrn
fn newSlots<T>() -> Slots<T>
```

An empty slab. The element type comes from the context:
`let mut people: Slots<Person> = newSlots()`.

## insert

```vyrn
fn insert<T>(s: modify Slots<T>, v: consume T) -> Handle<T>
```

Puts `v` in the slab and returns a handle to it. Reuses a free slot when there
is one: the first free position is the one after the live ones, where `v`
lands.

## alive

```vyrn
fn alive<T>(s: Slots<T>, h: Handle<T>) -> Bool
```

Whether `h` still names a live element of `s`. False for a handle from
another container, an out-of-range slot, a slot whose generation has moved
on, and a free slot: `remove` sets the generation the next `insert` will
issue, so a handle built by hand can match a free slot's generation.

## get

```vyrn
fn get<T>(s: Slots<T>, h: Handle<T>) -> Option<T>
```

The element `h` names, copied out, or `None` when `h` is not alive.

Use `s[h]` to read in place, or `if let Some(v) = s.tryAt(h)` when the value
does not outlive the test; neither copies.

## remove

```vyrn
fn remove<T>(s: modify Slots<T>, h: Handle<T>) -> Option<T>
```

Takes the element `h` names out of `s`: bumps the slot's generation, so every
handle to it is dead, and returns the slot to the free list. Answers the
element, or `None` when `h` was not alive, so removing twice is a no-op.

## count

```vyrn
fn count<T>(s: Slots<T>) -> Int64
```

How many elements are live.

## capacity

```vyrn
fn capacity<T>(s: Slots<T>) -> Int64
```

How many slots the table holds, live and free together.

## handles

```vyrn
fn handles<T>(s: Slots<T>) -> Array<Handle<T>>
```

A handle to every live element, in iteration order.
