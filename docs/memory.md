# Memory and ownership

Vyrn has no garbage collector, no reference counts and no runtime ownership
check. Every value has one owner. The language defines who owns a value from
its type and from the signatures it passes through; the compiler does not
guess. The compiler places every release, and a kernel re-checks the result on
every compile. A program the kernel cannot prove is refused with a named fix.

The first half of this page is for a person who writes Vyrn. The second half,
from "Where the rules live", is for a person who changes the compiler.

## A type that owns heap moves; any other type copies

A type owns heap when a value of it holds an allocation: `String`, `Array<T>`,
`SmallArray<T, n>`, `Map<K, V>`, `Stream<T>`, a function value, a type that
reaches itself (its recursive field is boxed), and every record, union or fixed
array with such a part. A type with an `impl Owned` counts too, one of numbers
alone included: its release ends what the number names, such as a socket.
`declared::owns_heap` in `vyrn-frontend` states the rule.

A value that owns heap moves when it is bound to another name, returned,
passed to a `consume` parameter or stored into a place. After a move the
source name is gone, and a use of it is refused:

```
fn main() -> Int64 {
    let s = "a" + "b"
    let t = s
    print(s)
    return 0
}
```

```
a.vyrn:3:0: `s` was moved here into the binding `t`
line 4: ... and `s` is used again here
  fix: `s.copy()` if both sides need a value
```

A branch of an `if` or `match` that yields a name bound outside it moves the
name into the result. In `let rel = if c { st } else { st + "/" }`, `st` is
gone after the join on the path that yielded it, so a later use of `st` is
refused, and the fix is `{ st.copy() }` in the branch. The branch that does
not yield `st` releases it at the join. `xs = if c { xs.push(1) } else { xs }`
hands `xs` back to itself and stays legal.

A value that owns no heap (a number, a `Bool`, a record or union of them)
copies on `let` and on assignment. A number, a `Bool` or another built-in value
that owns no heap is copied into a `consume` parameter too, and `f(consume n)`
gives it up. A record or a union still moves there, because its declaration may
make it a right that is used once.

## `.copy()` is the only way to have two

`x.copy()` makes an independent deep copy. It is the only copy of heap the
language makes; no assignment, call or return copies heap on its own. A type
can say what its copy is with `impl Copy for T { fn copy(self) -> T }`.
The copy of a value that holds a `T` calls it too, at any depth: in a field, an
array, an `Option`, a map, a case of a union, or a value a closure keeps. A
record that holds a `Slots` therefore copies to one whose `Slots` is a store of
its own, and a handle of the original names nothing in it. A type that refers
to itself, such as a tree, is copied like any other type, one call deeper at
each level.
A value that holds a type with a release and no `impl Copy`, such as a
`Task<T>`, cannot be copied, because both copies would release it. The same
holds where a copy is made for you: a closure that outlives its call, `m.keys()`
and `for k in m`.

Write an `impl Copy` that answers a value equal to its receiver. `parallelMap` and
the other functions of `std/parallel` hand each job a copy where they run on workers
and the value itself where they do not, so a copy that answers another value
gives the two runs different results.

The end of a value calls `release`, and the copy of a value calls the `copy` of
its parts, with no call written. So neither may wait there: do what waits in a
function that takes the value with `consume`, and write `await part.copy()` for
a part whose copy waits.

Every move diagnostic ends with a menu of `fix:` lines. `vyrn fix <file>`
applies the one entry that is an edit, `.copy()`. It refuses the others,
because each is a decision about ownership.

## A parameter borrows unless it says `consume`

A parameter has one of three capabilities. The capability is the calling
convention.

| Capability | Spelling | The callee may |
|---|---|---|
| `read` | `x: T` (the default) | observe the value |
| `modify` | `x: modify T` | change the value in place, exclusively |
| `consume` | `x: consume T` | own the value: release it or pass it on |

`read` and `modify` are second-class borrows. A borrow lives for one call. It
may not be stored in a field, pushed into a container, put into a
constructor, returned, captured by a closure that outlives the call, or passed
to a `consume` parameter. Because a borrow never escapes its call, it needs no
lifetime annotation.

A `fn` parameter follows the same rule, whatever value the caller passes. A
`consume fn` parameter handed to another `consume fn` parameter moves: the
callee owns the capture block and releases it once. A `read` one handed to a
`consume` one is refused, even where the caller passes a named function that
holds nothing; `cb.copy()` gives the callee a value of its own.

A `modify` or `consume` argument is exclusive: no other argument of the same
call may name it or a place overlapping it, because the callee could write or
free the one and then read the other. Places compare by path. `f(p.a, p.b)`
passes two fields apart; `f(p, p.a)`, `f(p.a, p.a)` and `f(p.a, p.a.b)` overlap.
A `modify` argument is a `mut` binding, or a field or an element of one. Every
element of an array is one path, so `f(xs[0], xs[1])` and `f(xs[0], xs)` overlap,
whatever the indices are. A `.copy()` is a fresh value, not a read: `f(x, x.copy())` is
accepted. So is a part that owns no heap, which the caller reads before the
call: `f(xs, xs.length)`. The caller sees the callee's writes after the call
returns. The receiver of a rebuilding builtin (`xs.copyFrom(xs)`) is put back,
not consumed, and `xs.append(xs)` is refused, because `append` consumes its
argument.

A rebuilding builtin (`push`, `append`, `reserve`) hands its receiver's buffer
to its result. `p.xs = p.xs.push(v)`, which `p.xs.push(v)` abbreviates, puts
the result back into the place it came from, so the receiver may be any place,
module state and a `modify` parameter included. Any other use of the result
takes the receiver, as `consume` does: `let ys = xs.push(v)` and
`p.a = p.b.push(v)` are refused where the body does not own the receiver or it
is an element. Two index expressions name one element where they read alike and
call nothing.

Module state given to a `modify` parameter is exclusive for the whole call.
With `let mut g`, `f(g)` and `f(g.xs)` are refused where `f`, or anything the
call runs, reads or stores into `g` by its name. A host import may run any
`export extern` function, so it counts as what those use. `g` counts whole:
`f(g.a)` is refused where `f` reads `g.b`.

A `consume` record parameter that the function returns on every path, changed
only field by field, is the result. The function works in the caller's
storage and writes no separate result, so `b = advance(b, dt)` copies no
record. `let c = advance(b, dt)` copies none either where `b` was bound in
the same block and holds a frame slot: `c` takes that slot. Otherwise the
call moves `b` into `c` once, as for a parameter `b`. A function that
returns anything else on one path copies its argument in and its result
out. Output, traps and releases are the same either way.

A receiver follows the same rule: `read self`, `modify self`, `consume self`.

A prefix `consume` at an argument takes a field out of a value the caller
holds: `take(consume p.name)` moves `p.name` and leaves `p` with a hole at
`.name`. The rest of `p` stays usable. A use of `p` as a whole, or a `drop p`,
is refused while the hole is open. A store into `p.name` fills the hole. An element is not a place a take reaches: `consume xs[0]` is
refused. A part read as a statement, `p.name` or `xs[0].s`, takes nothing and
leaves no hole.

A `modify` parameter may be taken too, whole or in part, where a store gives
its place a value again before the function ends: `let o = consume self`, then
`self = grown(o)`. So a function can match on a value it changes and hand its
parts on without a copy. Each way out needs the store: a `return`, a `?`, the
end of the body, and an `await`, where a cancelled wait ends the function. A
trap ends the program, and nothing reads the place after it.

## A result is owned, unless the signature lends it

`fn f(..) -> T` gives the caller its own `T`. A function may not return a
borrow: `return xs` from a `read` parameter is refused, with two fixes, declare
the parameter `consume` or return `xs.copy()`. An exported function owns its
result by the same rule.

A member of an `impl` or a `protocol` may lend a place inside its receiver
instead:

```
fn at(read self, i: Int64) -> read T {
    return self.vals[i]
}

fn atSet(modify self, i: Int64) -> modify T {
    return self.vals[i]
}
```

This is a projection. The body is a prologue of statements and one final
`return <place>`, where the place is a field and element chain rooted in
`self`, or an `if` whose arms are two such places. A projection is never called: its body is inlined at the access site,
so the borrow cannot outlive the expression that reads it. `a[i]` uses `at`,
`a[i] = v` uses `atSet`, and `for` uses `nth`; any other name is called as
`x.name(args)`. A projection on a free function is refused, because a free
function has no receiver to outlive the access.

`-> read Option<T>` is an optional projection. Its body is a prologue, one
`if <miss> { return None }`, a prologue that runs only on a hit, and
`return Some(<place>)`. It is consumed only by `if let`; the `Some` arm binds
the place, and no `Option` is built. `std/collections/slots` `tryAt` and `std/json`
`tryField` are the models.

## Loops and patterns borrow unless they say `consume`

`for x in xs` binds `x` as a borrow of each element, so `out.push(x)` is
refused. Two fixes exist: `for x in consume xs` takes the container, so each
`x` is owned and `xs` is gone after the loop; or `out.push(x.copy())`. A loop
over a value that is not a place, such as `for x in make()`, owns its
elements without the word, because nothing else holds that container.

A payload binder in `match` or `if let` borrows from the scrutinee. `match
consume s { .. }` takes `s`, and each binder is owned. A refutable `let`
(`let Node(l, r) = t`) binds in the enclosing scope and traps when the
variant does not match; its binders borrow as a `match` arm's do.

An `if`, a `match` or a `??` may read a place on one side and make a value on
the other: `(m[k] ?? []).length`, `for x in m[k] ?? []`, `if c { p } else {
make() }`. The result is a borrow, as if both sides read a place. The function
owns the made value: it releases the value where the block ends, or as soon as
the expression is done if its result owns no memory, such as a number. Write
`m[k].copy() ?? []` for a value to keep or change.

`m.getOrInsert(k, []).push(v)` copies nothing: the array grows in its entry.
The entry is found before the statement changes it, so a value that changes the
map is refused there. Compute it in a `let` first.

A value read out of a place is an alias of that place. `let a = b.xs[0]`
followed by a store of `a`, or by `consume a.name`, is refused, because `b.xs`
still owns the element. `let a = consume b.f` takes the field instead.
So is `xs[0] = xs[1]`, even where the two indices are equal; the fix is
`xs[1].copy()`.
A change through such a name is refused too: after `let mut u = users[0]`, a
store `u.age = 1`, or a call `birthday(u)` with a `modify` parameter, would
change `users`. Write `let mut u = users[0].copy()` if the change is for `u`
alone, and `users[0].age = 1` if it is for the array. A value that owns no
memory, such as an `Int64` or a record of numbers, is copied by the `let`, so
`u` may change.
A `let mut` name that owns its value stays an owner: `s = xs[1]` stores a copy
and releases the value `s` held.
A store into a `modify` parameter name releases the value the slot held and
stores a copy of a borrow, as a `let mut` name does; the caller owns what the
slot holds after the call.
A write to the place ends every alias that reads out of it; a later read of
the alias is refused.
The parts of an expression run in written order, and one that is a name aliases
it until the expression ends. So `show(s, app(s))`, where `app` changes the text
`s`, is refused. `show(s.copy(), app(s))` passes the text from before the
change, and `let n = app(s)` before `show(s, n)` the text from after it. A value that owns no memory needs no copy: `m + inc(m)` adds the `m` from
before the call.

## Module state is never taken

A top-level `let` is module state. Any function may read or write it, and a
store into it releases the old value. No function may take it: returning it,
passing it to a `consume` parameter or looping over it with `for .. in
consume` is refused. Copy it with `.copy()`.

## Identity is a handle into a container you own

A program that needs a graph, a free list or two names for one node keeps the
nodes in `std/collections/slots`. `Slots<T>` is a container; `Handle<T>` is a plain value
that owns no heap and copies freely. `slots[h]` traps on a dead handle, as
`a[i]` traps out of range. `slots.get(h)` answers `Option<T>` and
`slots.tryAt(h)` lends the element under `if let`. `remove(slots, h)` hands
the element back and bumps the slot's generation, and dropping the container releases every node. A dead
handle is a value-level miss, never a use after free. `std/collections/slots` is ordinary
Vyrn.

## A type can say how it is released and that it must be used

`impl Owned for T { fn release(consume self) { .. } }` gives `T` its own
release. A type without one is released part by part, a type that reaches
itself included: the compiler writes one release walk per type, and the walk
of a part on the cycle calls it again. Declare a release only when it does more
than release the parts.

A declared release takes its value whole, so only the module that declares
the type takes a value of it apart. There, `consume x.field` and a `match`
that takes `x` are allowed, and the block's exit releases the parts left one
by one, without the declared release. Elsewhere both are refused: take the
part out through a function of the type's module, or move the release onto the
part.

A union releases the value of the case it holds, by that case's own release if
it has one. With `type Conn = Idle | Socket` and an `impl Owned for Socket`, a
`Conn` that holds a `Socket` closes it wherever the `Conn` ends.

A pattern on a value with its own release, or on a union with such a case,
reads the value unless `consume` is written: `match open() { Socket(fd) => .. }`
closes the socket after the `match`. `match consume s` and `let Socket { fd } =
consume s` take it apart, so its release does not run, and only the module of
`Socket` may write them.

A release takes `self` apart: `consume self.field` takes a part, and one
`match consume self` takes a union. Every other move of `self` is refused, and
so is a closure that outlives its call and captures `self`, because a new owner
would release it by calling this release. The release owns `self`, so the end
of its body releases every part it did not take, on every path. A part with a
release of its own runs it then, after the body's own statements.

A record with no release of its own releases its fields in the order of their
names, on every target. Two record types with the same fields are
interchangeable, so the order of a declaration does not decide it.

`impl MustUse for T` gives `T` an obligation: its owner discharges it exactly
once on every path, by passing it to a `consume` parameter, returning it, or
`drop`. A `read` or `modify` parameter borrows the value, so the caller keeps
the obligation and the callee may not dispose of it. `std/types/builtins` declares
`impl MustUse` for `Stream<T>`, whose release closes it, so `drop s` and
`close(s)` both dispose of a stream, and `for .. in` takes it as a `consume`
parameter does. A must-use type with a release and no `impl Copy` has no
copy. A must-use temporary fills only a position that takes it. A
store over a must-use value still held is refused: dispose of the old value
first. A name bound to a value with no parts, such as `None` or `[]`, holds
nothing to dispose of. `for t in consume xs` over a must-use element owns
each `t`: the body disposes of it, and a `break` or `return` that leaves
elements unreached is refused. A binder of a `match consume` arm owns its
payload the same way: the arm disposes of it. An array, a map, a union, an
`Option` or a `Result` that holds a must-use value is itself must-use. A
record is must-use only when it declares `impl MustUse`: a must-use field
leaves with the record's release, and `drop` may release such a record. A path that never disposes of
a must-use value, or disposes of it twice, is refused.

A `Task<T>` is an owned value with a release and no obligation. Its release,
the member of `std/task`'s `impl Owned for Task<T>`, gives up the right to the result and leaves the task
running; the task's root frees the task's block when it ends. `drop`, a
store, `clear`, a cancellation edge and the release of a holder place it as
any release.

## A region frees a group at once

`region { .. }` opens an arena. Every String the block allocates comes from
the arena, and the arena is freed when the block exits. A value the region
allocated may not be stored where it outlives the region: a variable from
outside, module state, or an entry of a map from outside, its key included. It
may not be passed to a `consume` parameter inside the region. A function that
changes an array made in the region could move an element out of it, so the
call is refused if the function can also reach module state that holds heap or
gets a `modify` argument from outside. A value the block returns is the
caller's to release.

A region that holds an `await` has an arena of its own, so other tasks and
fork branches never bump or free it. A suspension inside it makes the arena
outside current again, and the resume swaps the region's back. Its closing
brace, a `break`, a `continue` and a cancellation free its arena; a `return`
hands its chunks to the arena outside, as a `return` out of any region carries
its blocks out.

## A region can use your own allocator

`region in a { .. }` takes its memory from `a`. Everything allocated until the
closing brace comes from there: strings, arrays, maps, and what called
functions allocate.

```vyrn
import { print } from "std/io"
import { Bump, Places, units } from "std/allocators"

fn page(rows: Int64) -> String {
    let mut out = ""
    for i in 0..rows {
        out = out + "<li>\{i}</li>"
    }
    return out
}

fn main() -> Int64 {
    let mut memory = Bump.of(units(1000000))
    for request in 1..4 {
        region in memory {
            print("\{page(request * 100).byteLength}")
        }
    }
    return 0
}
```

Each request has one million bytes at most. If one needs more, the program ends
with `a region's allocator has no room for a block`.

### Continue when a region is full

Add an `else`, and the program goes on:

```vyrn
import { print } from "std/io"
import { Bump, units } from "std/allocators"

fn main() -> Int64 {
    let mut memory = Bump.of(units(4000))
    let mut names = ["Ada"]
    region in memory {
        let mut changed = names.copy()
        for i in 0..1000 {
            changed.push("guest \{i}")
        }
        names = changed
    } else {
        print("too many guests")
    }
    print("\{names.length}")
    return 0
}
```

This prints `too many guests` and `1`. If a block does not fit, the region stops
where it is, its memory is freed, and the `else` runs. The `else` finds every
variable from outside as it was before the region, so `names` has one name.

To make that possible, the outside variable gets its new value only when the
region ends. Such a region can do less than others:

- It may assign an outside variable, but it may not change one in place, read
  one after assigning it, pass one to a `modify` parameter or move one. Copy it
  in the region, change the copy, and assign it at the end, as `changed` above.
  The copy costs time and memory in proportion to its size, so the compiler
  never makes it for you. Numbers and other values without heap memory have no
  such limit.
- It may not print, write files, use the network, wait, or store to module
  state, because an `else` cannot undo that. It may read files, the clock and
  module state. Do the rest after the region.
- `return`, `?`, `break` and `continue` may not leave it. Set a variable, and
  leave after the region.
- Work given to `std/parallel` and `parallel` runs on one thread inside it.

If a region without an `else` is full and stands inside one with an `else`, that
outer `else` runs. Any other error, such as an index out of range, still ends the
program.

### Write your own allocator

`std/allocators` has two allocators. `Bump` never reuses memory before the region
ends. `FreeLists` uses freed blocks again. To write your own, implement
`Places`:

```vyrn
import { print } from "std/io"
import { Places } from "std/allocators"

/// Places each block before the one before it.
type Down = { size: Int64, low: Int64 }

impl Places for Down {
    fn room(self) -> Int64 {
        return self.size
    }

    fn place(modify self, units: Int64) -> Option<Int64> {
        if units > self.low {
            return None
        }
        self.low = self.low - units
        return Some(self.low)
    }

    fn free(modify self, at: Int64, units: Int64) {}

    fn reset(modify self) {
        self.low = self.size
    }
}

fn main() -> Int64 {
    let mut a = Down { size: 1000, low: 0 }
    region in a {
        let names = ["Ada", "Grace"]
        print("\{names[0]} and \{names[1]}")
    }
    return 0
}
```

An allocator chooses numbers, not addresses. The runtime owns the memory and
checks each choice before it uses it. If a block would lie over one in use or
outside the room, the program ends with a message, so a wrong allocator cannot
damage another value.

A value may leave its region. The region's memory is freed after the region has
ended and the last value from it is freed. One small value you keep therefore
holds all of that memory.

- The allocator is a local variable or a `modify` parameter, and nothing inside
  the region may use it.
- The region may not hold an `await`.
- The allocator's functions may not print, read files or have any other effect.
  The error is at the function that does.
- What an allocator allocates for itself comes from outside its own region. If
  regions stand inside each other, that is the next region out, whose allocator
  is asked too. If every `place` allocates, each region you add at least doubles
  the work of the outermost one, so an allocator for nested regions should
  allocate rarely or not at all, as `Bump` does.
- A block costs more than one from the heap, because each asks your code. Use a
  region to limit memory or to keep one job's memory apart, not for speed.

## The compiler places every release

A program never frees memory by hand. `drop x` releases any value that owns
heap early, as the end of its scope would; it is never required.

The compiler releases an owned value at each exit where it is still held:

- the end of the block that bound it;
- a `return`, and a `?` that propagates;
- a `break` or `continue`, for the frames the loop body opened;
- a cancelled `await`, for what a `return` there would release; a released
  task handle leaves its task running;
- the end of a `match`, `if let` or `for` that owns a temporary scrutinee;
- the end of an arm, for a payload binder the arm did not move;
- each edge of a join where one path consumed the value, or a part of it,
  and another did not; each `break` out of a loop is an edge of the join
  after it.

A store releases the value its place held, unless the place owns no heap or
the value hands the place back (`xs = xs.push(v)`). Releasing a record, union
or container releases its places; for a union, only the live case.

The editor's hover says, per binding, whether it is reclaimed, how, and the
reason when it is not. A binding whose type owns no heap has no row.

`vyrn why --cost <file>` prints, per function, the lines that allocate, copy,
grow a container, enter an allocating function of another file or keep a
check, and how many loops enclose them. A copy the compiler makes where the
program wrote none says why. A function with none prints nothing.
An excerpt from `examples/nbody.vyrn`:

```
fn fixed9(v: Float64) -> String
   26           allocates `String`: rendering a value as text
   28  loop 1   allocates `String`: joining Strings
   30           allocates `String`: rendering a value as text, `String`: joining Strings
fn offsetMomentum(bodies: Array<Body>) -> Array<Body>
   95           index check: it needs `bodies` non-empty, and `bodies` is a parameter, so the function cannot know what its callers pass; only a `read` parameter takes a `where` clause that could state it
```

A kept check names what it guards (index, slice, division, shift, `where`
rule or clause) and says what it needs, in the form the source would test.
The reason is one of these: the value is read from input; it is the result of
a call, whose signature does not state the fact; it is a parameter, and the
fix is a `where` clause on it where one can state the fact; a call in the loop
may resize the array; it is read from a field, an element or module state; the
loop moves a counter its condition does not tie to the check; or the compiler
cannot show it.

`vyrn emit-lowered <file>`
prints the named core, where each release is an explicit `drop` and `!` marks
an owned name:

```
fn main()
  {
    let s! = fn greet(read lit "ada")
    let @t1 = read s!.byteLength
    let @t2 = prim gt(@t1, lit 3)
    if @t2
      {
        do builtin print(read s!)
      }
    drop s! minus []
    return lit 0
  }
```

## What the compiler refuses

An ordinary value that owns heap never leaks by omission: where a release is
owed, the compiler places it. What the compiler refuses is a program in which
one owner is not enough:

| Refused | Example sentence |
|---|---|
| A use after a move | `` `s` was moved here into the binding `t` `` |
| A use after a `consume` (the second consume would free twice) | `` `s` is used here but was already consumed by `take(..)` on line 6 `` |
| A `consume` inside a loop of a value bound outside it | `` `x` is consumed by `take(..)` inside a loop, so it would be used again on the next iteration `` |
| A borrow that escapes: stored, returned, captured, consumed | `` `ys` may not be returned `` |
| A write to a place while an alias reads out of it | `` `t.xs[..]` is written here while `before` still reads out of it `` |
| A `modify` argument read again in the same call | `` `a` is passed to `bump` as `modify` and read again in the same call `` |
| A `consume` argument passed again in the same call | `` `x` is consumed by `g(..)`, and `x` is passed to the same call `` |
| A whole use of a value with a hole | `` `p.name` was taken out of `p` here `` |
| A `modify` parameter with no value where the function ends | `` `b.s` holds no value where the function ends `` |
| A must-use value never disposed, or disposed twice | `` `s` is a `Stream<Int64>` and is never disposed `` |
| A `break` out of a loop that owns must-use elements | `` `t` does not reach every element of `xs`: a `break` or a `return` leaves the rest undisposed `` |
| A store over a held must-use value | `` `t` holds a must-use value, and a store over it would release it undisposed `` |
| A region value that escapes the region | ``cannot store a heap value into `kept`, which outlives the enclosing `region` `` |
| A take of module state | `` module state `names` may not be passed to a `consume` parameter `` |

Each sentence is followed by `fix:` lines. `compiler/vyrn-cli/tests/all/refusals.rs`
holds one minimal program per refusal and pins its whole sentence.

Module state is not released at exit; it lives until the process ends. An
audited build releases it before its report: first the bindings whose release
runs a declared `release`, then, once the tasks those releases forked have
ended, the rest.

## The run-time layout

The target is wasm32. A pointer is 4 bytes.

- The `intrinsic type` declarations of `Array`, `BoundedArray` and `Map` in
  std state each header's fields in run-time order, and the emitter reads
  them through `prelude::layouts`. An `Int32` field is an address.
  `std/runtime` loads a field as `load64At(base, "Array.len")`; the core
  builder lowers it to a load at `base` plus the field's offset, and a name
  no declaration states or a width the field does not have fails the build. The fields are layout, not record fields: `xs.len`
  is refused everywhere.
- An `Array<T>` is one word: the address of a block holding its `len` and
  `cap`, then the elements from `layout::array_block`'s size. Address 0 is
  the empty array, and the lowest `wasm::ZERO_PAGE` bytes of memory are its
  header: they are the shadow stack's floor, so nothing writes them. A
  growth moves the block, and the operation hands the new address back to
  the receiver's place, as an in-out value.
- A `String` is an `Array<UInt8>` at run time: the same block, header and
  bytes, with no terminator. A literal lives in the data segment with
  `cap == len`, behind a class word of 0, the one header word `free` reads,
  so a literal is never freed and an append copies it first.
- A record's fields sit in descending alignment, then by name, whatever order
  its type declares (`in_layout_order` in `vyrn-codegen`). No field pads
  before another.
- A `read` or `modify` aggregate argument is passed as its address, and the
  callee uses it there. A `read` one is copied in where the callee may store
  into module state that can hold it: an aggregate, or state that owns heap.
  A `modify` argument of one word is loaded at entry and stored back at
  return. A `consume` aggregate argument is
  used at its address: during the call only the callee touches it, because
  every call passes an out-pointer apart from it, and the caller never reads
  it after. An `export` or `gen` function with an aggregate result copies it.
- A boxed union's record lives in its own block.
- A function that waits keeps its frame in a heap block, not on the shadow
  stack. The block holds every local and parameter, 8 bytes each and 16 for a
  `V128`. The call that enters the function allocates it; the step that
  returns or is cancelled frees it, so the free audit sees each one.

The allocator is a segregated free list in `std/runtime`, four size classes
per power of two, with an eight-byte block header. The region arena routes
through `strNew`. Only `std/runtime` may import `std/runtime/memory`, the raw loads,
stores and host calls; the loader refuses any other importer.

## Where the rules live

Each rule has one home. The names below are the entry points.

- `vyrn-frontend/src/declared.rs`: `Owned` answers what owns heap
  (`owns_heap`), how a type is released (`release_kind`, a `DropKind`) and
  whether it must be used. `None` means "do not release", so an unknown type
  leaks rather than frees twice.
- `vyrn-frontend/src/prelude.rs`: every builtin's signature, with a
  capability per parameter, so a builtin borrows, modifies or consumes by the
  same rule as user code.
- `vyrn-frontend/src/own.rs`: the release vocabulary (`Release`, `Exit`,
  `DropKind`), and the memory rows (`MemoryRow`). `own::analyze` makes one `Ownership` per program, hands it
  to the placer it is given, and memoizes it for the command.
- `vyrn-lower/src/core.rs`: `core::build` lowers a body into the named core.
  Every value has a name, every access is a place, and every release is a
  `St::Drop`. `core::augment` is the placer.
- `vyrn-lower/src/kernel.rs`: the linear judgment. `kernel::check` refuses a
  body; `kernel::placement` reports the releases it is missing.
  `Kernel::exclusive` states the exclusivity of a `modify` or `consume`
  argument, by path.
- `vyrn-lower/src/effects.rs`: what a call may do. `Judged::lend_rules`
  refuses a call that uses the module state it is given as `modify`.
- `vyrn-lower/src/kernel/state.rs`: the linear judgment's `State` at one
  point of the walk, as layers over the state a branch forked from.
- `vyrn-lower/src/typed.rs`: the typed judgment.
- `vyrn-lower/src/rules.rs`: how the kernel, the typed judgment and the
  builder state a refusal. The rows are `vyrn_frontend::rules::Rule`'s.
- `vyrn-lower/src/pipeline.rs`: the driver. `vyrn_lower::refusals` returns
  the typed judgment's refusals, or else the kernel's, as one list in source
  order. It states no rule itself.
- `vyrn-codegen/src/direct.rs`: the emitter reads each `St::Drop` and each
  placed `Release` row and emits a call. It places nothing.

## How a release is placed

`core::augment` runs inside `vyrn_lower::analyze`. It builds the core of every
instance, `test` and `bench` body, then asks `kernel::placement` of each
frame. Both steps read other functions only through summaries, so each runs
over the bodies on every thread (`core::in_parallel`), and the rows land in
body order. The kernel walks the body in placement mode. Where an owned name is
still held at an exit and no release stands there, it records a `Missing` row
(`MissingKind` says whether at an exit, on a join edge, at an arm's end or at
a store), treats the name as released and goes on. `augment` turns each row
into a `Release`, keyed by the node the emitter walks, and writes the
`MemoryRow`s. A function with new rows is built again, so the core states
each release as a `St::Drop`. A refusal no placement repairs (a second
consume, a use after a release) is kept as the kernel's refusal.

A generic function is also judged once as written, with every type parameter
treated as owning heap, so a generic that is wrong for a `String` is refused
even if no caller instantiates it at one. Each projection body is judged on
its own, because no instance builds it.

A name is `Held`, `Gone` or `Static` (bound to a literal: nothing to release
until a store gives it a value). At every join, each owned name and each hole
is in the same state on every edge that reaches it; a path that returned,
broke or trapped reaches no join. Around a loop, a name bound outside has the
same state at the back edge as at entry, and a name bound inside is consumed
before the back edge.

Ownership and release are separate questions. `Kernel::owned` answers whether
the body owns a name, which holds for every value. `Kernel::releases` answers
whether it owes a release, which holds only for heap. A name that owes a
release moves at every take; one that owes none moves only into a `consume`
parameter.

A borrow is a name the body does not own whose type owns heap. A read out of
a place is an alias of the place: a take of it is refused, and a write to the
place, including a `modify` argument, ends it. A borrow with no place (a
parameter, a second name for one, a capture) carries a `core::BorrowKind`,
and a take of it is refused. A call that may store into module state ends
every borrow of that global (`effects::writes_state`), including a borrow it
takes as an argument, since the callee reads that until it returns.

A body the core cannot build returns a `Gap`. The kernel reports it as
"internal error: the core cannot state ..., so `f` is not judged", and the
emitter refuses to emit it. A gap is a compiler defect, never a user error.
So is a store the plan states against the kernel's state: a held name the
store does not release, or a release before a store over a name already gone.
So is a join or a back edge the plan did not repair: a join whose edges
disagree on a name one of them took, a back edge where a name is gone and
nothing took it, or a release around a hole its path still holds. The kernel
reports each as "internal error: the kernel reached ...; please report it"
(`KernelDefect`).

## Diagnosing a refusal

`VYRN_NO_KERNEL=1 vyrn check <file>` stands the kernel aside. A refusal that
survives it is the checker's or the typed judgment's; one that disappears is
the kernel's. `refusals.rs` records the owner of each sentence this way, and
`testsweep.rs` runs every Vyrn program written inside a test's string
literals both ways. A program only the kernel refuses is a finding.

`columns.rs` holds every refusal to a real token, so the editor underlines the
name, not the whole line. A kernel refusal sits on the reader's spelling of the
use it refuses, which the builder records per statement and name
(`core::Body::ends`); an obligation row sits on its binder
(`core::NameInfo::binder`). A spelling on another line than the refusal's
leaves column 0.

## The free audit checks the emitted module

The kernel claims, statically, that every owned name is released once. The
free audit checks that claim at run time, on the emitted wasm, so it also
sees defects in the emitter and the runtime.

Set `VYRN_LEAK_CHECK=1` in the compiler's environment. `std/runtime`'s
allocator then counts every block (`auditBirth`, `auditDeath`) and the
emitter calls `auditInit` first in `_start` and `auditExit` last. The program
reports:

- a double or foreign free: one line on standard error and exit 134, at the
  site;
- residue at exit: `free audit: N block(s), M bytes, never freed` and exit 135;
- otherwise its own exit code.

The audit fills every freed block with `0xA5` bytes, so a read after a free
reads a wrong value instead of the stale one. A run that compares its output,
such as `tests/shapesweep.rs`, then reports the use after free.

An unaudited build emits no audit call, and `Module::sweep` drops the audit
functions, so a shipped module holds none of it. The generator host and the
language server never reach it.

`vyrn run --profile` (or `VYRN_PROFILE=1`) builds the audit with one more
piece. Before each row of the root file that allocates, copies, grows a
container or enters an allocating function of another file, the emitter sets
the global `SITE` to the row's site: its function, line and verb. The block
header's liveness word then holds `SITE + 1`, and the hooks add each birth and
death to the site's counter row in a static table. A block that a function of
another file makes counts at the last site that ran, which is the calling
line. The host reads the table after `_start`. The profile build does not exit
135 on residue; it reports the residue.

The profile build also counts each call path's calls, operations and blocks
(`paths.rs`). A second memory, `__vyrn_paths`, holds one record per path: the
function, the path that called it, and its counters. A rewritten body
(`wasm::count`) enters its record at each call and restores its caller's after
it; a function already on the path enters the record it has. The audit hooks, their
operands and the site writes are marked as the instrument's and left out, and
the calls they make count against a scratch record, so the sum equals what the
module executes without the instrument. `std/runtime/memory`'s `site(size)` counts a block
at the path that allocates it. The heap begins at `STATICS_LIMIT` with the
instrument's statics or without them, so the allocation at which `memory.grow`
runs is the plain build's.

The audit is a test instrument, not a language rule. `tests/residue.rs` runs
every corpus program under it on both engines against a baseline of `clean`,
`leak N` and `other` rows. A double free fails whatever the baseline says; a
`clean` row that leaks fails; a `leak N` row may only shrink. `tests/all/memory.rs`
runs selected shapes under it, and `tests/shapesweep.rs` generates the shapes of
stores, reads and removals and runs each accepted one under it on both engines.
The audit stays until the kernel has a second oracle that catches what the
audit catches.
