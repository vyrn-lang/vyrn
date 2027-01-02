# std/gpu/rearrange

Running folds, filters and sorts of arrays on a device, which stay there. Each is a `parallel`
loop, so a program can write the next one the same way.

## Rearranges

```vyrn
protocol Rearranges { fn scan<T>(self, xs: DeviceArray<T>, f: fn(T, T) -> T effects trap) -> DeviceArray<T>; fn filter<T>(self, xs: DeviceArray<T>, f: fn(T) -> Bool effects trap) -> DeviceArray<T>; fn sort<O: Order>(self, xs: DeviceArray<Elem<O>>) -> DeviceArray<Elem<O>> }
```

A device that gives the elements of an array in another order, or some of them, or their
running folds. Each gives the same answer.

### `fn scan<T>(self, xs: DeviceArray<T>, f: fn(T, T) -> T effects trap) -> DeviceArray<T>`

The running folds of `xs` by `f`: element `i` of the answer is `xs[0]` to `xs[i]`
folded. Where `f` rounds, each device still gives one answer: a run of 64 elements
folds from its first, and the answers of the runs before it are scanned the same way.

### `fn filter<T>(self, xs: DeviceArray<T>, f: fn(T) -> Bool effects trap) -> DeviceArray<T>`

The elements of `xs` that `f` holds for, in order.

### `fn sort<O: Order>(self, xs: DeviceArray<Elem<O>>) -> DeviceArray<Elem<O>>`

The elements of `xs` in the order `O` of `std/sorting`, such as `Asc<Person, age>`.
Two that tie stay in the order they had.
