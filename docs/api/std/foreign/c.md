# std/foreign/c

Builds the C libraries that `vyrn.json` names, and calls their functions.

It writes one C function per call, which includes the library's own headers, and clang
compiles it with flags that make a conversion that loses a value or changes a pointer an
error. So clang holds each declaration to the header, at the declaration's line. It cannot
hold a 64-bit integer that an array lends or a call writes: `long` and `long long` are two
types of one size, and which one the header says is not in the declaration, so that address
crosses as `void*`.

## library

```vyrn
fn library(lib: ForeignLibrary) -> Translation
```

Writes the C that calls `lib` and builds it with the library's own sources.

The keys it reads, each an array of strings:

- `headers`: the headers that declare what the program calls, as `#include` takes them
- `sources`: C files compiled into the program
- `include` and `search`: the folders searched for headers and for libraries
- `link`: the system's libraries, as `-l` takes them
- `define`: macros defined before the headers, `NAME` or `NAME=VALUE`
