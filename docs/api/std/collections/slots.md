# std/collections/slots

A generational slab over `Array`, in Vyrn.

A `Handle<T>` is a plain value: a slot, the generation live when it was
issued, and the identity of the container that issued it. It owns no heap, so
it copies freely and is never released.

```vyrn
import { print } from "std/io"
import { Slots } from "std/collections/slots"

type Person = { name: String }

fn rename() -> Option<Person> {
    let mut people: Slots<Person> = Slots.new()
    let h = people.insert(Person { name: "ada" })
    people[h].name = "lovelace"  // stops the program if `h` is dead, as `a[i]` does out of bounds
    if let Some(p) = people.get(h) {
        print(p.name)
    }
    return people.remove(h)  // every copy of `h` is dead from here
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

## Slots.new

```vyrn
fn Slots.new<T>() -> Slots<T>
```

An empty slab. The element type comes from the context:
`let mut people: Slots<Person> = Slots.new()`.

## Slots.insert

```vyrn
fn Slots.insert<T>(modify self: Slots<T>, v: consume T) -> Handle<T>
```

Puts `v` in the slab and returns a handle to it. Reuses a free slot when there
is one: the first free position is the one after the live ones, where `v`
lands.

## Slots.alive

```vyrn
fn Slots.alive<T>(self: Slots<T>, h: Handle<T>) -> Bool
```

Whether `h` still names a live element. False for a handle from
another container, an out-of-range slot, a slot whose generation has moved
on, and a free slot: `remove` sets the generation the next `insert` will
issue, so a handle built by hand can match a free slot's generation.

## Slots.get

```vyrn
fn Slots.get<T>(self: Slots<T>, h: Handle<T>) -> Option<T>
```

The element `h` names, copied out, or `None` when `h` is not alive.

Use `s[h]` to read in place, or `if let Some(v) = s.tryAt(h)` when the value
does not outlive the test; neither copies.

## Slots.remove

```vyrn
fn Slots.remove<T>(modify self: Slots<T>, h: Handle<T>) -> Option<T>
```

Takes the element `h` names out: bumps the slot's generation, so every
handle to it is dead, and returns the slot to the free list. Answers the
element, or `None` when `h` was not alive, so removing twice is a no-op.

## Slots.capacity

```vyrn
fn Slots.capacity<T>(self: Slots<T>) -> Int64
```

How many slots the table holds, live and free together.

## Slots.handles

```vyrn
fn Slots.handles<T>(self: Slots<T>) -> Array<Handle<T>>
```

A handle to every live element, in iteration order.
