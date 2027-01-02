---
title: "C libraries"
description: "Call a C library from Vyrn: declare its functions, wrap them in a type, and let the compiler free memory."
group: "Other systems"
order: 10
---

## Name the library {#name}

The example library averages measurements. This is its header, `c/meter.h`:

```c
typedef struct meter meter;

meter *meter_open(const char *name);
void meter_add(meter *m, double value);
double meter_mean(const meter *m);
void meter_close(meter *m);
```

`vyrn.von` gives the library a name and lists its files:

```von
import type { Project } from "std/project"
import type { CLibrary } from "std/foreign/c"

Project {
    libraries: [
        "meter": CLibrary {
            headers: ["meter.h"],
            include: ["c"],
            sources: ["c/meter.c"],
        },
    ],
}
```

`CLibrary` says that the library is C. `sources` are C files that are compiled into the program.

For a library that is installed on the machine, write `link: ["sqlite3"]` instead.

## Declare its functions {#declare}

```vyrn
extern "meter" type meter
extern "meter" fn meter_open(name: String) -> Option<meter>
extern "meter" fn meter_add(m: meter, value: Float64)
extern "meter" fn meter_mean(m: meter) -> Float64
extern "meter" fn meter_close(m: meter)
```

| In the declaration | In C |
| --- | --- |
| `meter` | `meter *`, never `NULL` |
| `Option<meter>` | `meter *`, and `None` is `NULL` |
| `String` | `const char *`, a copy |
| `Float64` `Int32` | `double`, `int` |
| `Array<Float64>` | two arguments: `const double *` and the number of elements |
| `modify Int32` | `int *`, which the function can change |

clang compares each declaration with the header. With one argument too many, the program does not build, and the error names the line of the declaration.

## Pass a struct {#structs}

Declare a C struct as a record with the same fields, in the same order:

```vyrn
extern "meter" type reading = { at: Int64, value: Float64 }
extern "meter" fn meter_add_all(m: meter, readings: Array<reading>)
extern "meter" fn meter_last(m: meter) -> reading
```

C reads the array in place, without a copy. In Vyrn it is an ordinary record: `reading { at: 0, value: 20.5 }` builds one.

clang checks the fields against the header.

## Give C a function {#callbacks}

```vyrn
extern "meter" fn meter_each(m: meter, see: fn(Float64))
```

In C, the parameter is a function pointer, `void (*see)(double)`. C can call it until `meter_each` returns:

```vyrn
meter_each(m, value -> print(value))
```

If C calls it later, or on another thread, the program ends with a message.

## Let other tasks run {#waits}

A call blocks all tasks until it returns. For a function that takes long, write `effects waits`. The call then runs on another thread, and you `await` it:

```vyrn
extern "meter" fn meter_scan(from: Int32, to: Int32) -> Float64 effects waits

fn scan() -> Float64 {
    return await meter_scan(0, 1000)
}
```

Calls can then run at the same time. Check in the documentation of the library that it allows this, because the compiler cannot.

Another thread costs about 25 microseconds, so leave short calls as they are.

## Wrap it in a type {#wrap}

A function cannot be exported. The module exports a type instead:

```vyrn
export type Meter = { at: meter }

impl Owned for Meter {
    fn release(consume self) {
        meter_close(self.at)
    }
}

impl Meter {
    fn open(name: String) -> Option<Meter> {
        let Some(at) = meter_open(name) else { return None }
        return Some(Meter { at: at })
    }

    fn add(self, value: Float64) {
        meter_add(self.at, value)
    }

    fn mean(self) -> Float64 {
        return meter_mean(self.at)
    }
}
```

`release` runs when a `Meter` goes out of scope. The [ownership rules](/guide/ownership.html) then apply to the C value: it is closed once, and cannot be used afterwards.

Other modules cannot read the field `at`. They call the methods:

```vyrn
import { Meter } from "./meter"
import { print } from "std/io"

fn main() -> Int64 {
    let Some(m) = Meter.open("kitchen") else { return 1 }
    m.add(20.5)
    m.add(22.5)
    print(m.mean())
    return 0
}
```

## What the compiler cannot check {#trust}

- C code can write outside its memory. Vyrn cannot prevent that.
- C must not keep a `String` or an array after the call, because Vyrn frees it.
- A web page has no thread for `effects waits`, so a build for a page refuses it.
- Calls with `effects waits` can run at the same time. The library must allow it.

A program that calls C needs `clang` to build and to run with `vyrn run`. It cannot be built for WebAssembly.

For a library in Rust, see [Rust crates](/guide/rust-crates.html).

A dependency can only use C if your own `vyrn.von` allows it. See [Projects and dependencies](/tooling/projects.html#c).
