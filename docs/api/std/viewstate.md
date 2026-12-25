# std/viewstate

The state of the components a view shows, which outlives each render of it.

A `.vyx` component declares what each copy of it keeps in a `state` block, and the
module `std/vyx` writes calls this one. A copy is known by its place: the components
it stands in, its position in each template, and the `:key` of each `v-for` around
it. Only the code of an event stores state, so a render on a server leaves nothing
behind for the next. A copy that no event changed is not here, and shows the values
its block starts with.

## stateOf

```vyrn
fn stateOf(place: String) -> String
```

The state stored for the copy at `place`, as JSON, or `""` when no event changed it.

## shownState

```vyrn
fn shownState(place: String) -> String
```

[`stateOf`](#stateof) for a view that shows the copy, which keeps its state for the next one.

## keepState

```vyrn
fn keepState(place: String, was: String, now: String) -> Unit
```

Stores `now` for the copy at `place`, unless the event left `was` as it was.

## rowPlace

```vyrn
fn rowPlace(place: String, key: String) -> String
```

The place of the row `key` of a loop at `place`. The length keeps a key that holds
a `/` from reading as a place inside another row.

## dropUnshown

```vyrn
fn dropUnshown() -> Unit
```

Drops the state of every copy no view showed since the last call.
