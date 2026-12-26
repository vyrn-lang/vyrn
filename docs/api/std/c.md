# std/c

Text and pointers a C library hands back, for the code the compiler writes.

The compiler writes the calls of this module around a C declaration whose
signature says String, bytes or a C type, so no program imports it.

## textForC

```vyrn
fn textForC(s: String, name: String) -> Unit
```

Ends the program where `s`, which the C function `name` takes, holds a NUL:
C would read the text up to it.

## bytesForC

```vyrn
fn bytesForC(s: String, name: String) -> Array<UInt8>
```

The bytes of `s`, which the C function `name` takes, and a NUL.

## bytesFromC

```vyrn
fn bytesFromC(at: Int64) -> Option<Array<UInt8>>
```

A copy of the bytes at `at` up to their NUL, or `None` for NULL.

## textFromC

```vyrn
fn textFromC(at: Int64) -> Option<String>
```

`bytesFromC` as text. Bytes that are not UTF-8 end the program: a signature
that says `Array<UInt8>` takes them as they are.

## needPointer

```vyrn
fn needPointer(at: Int64, name: String) -> Int64
```

`at`, where the C function `name` promised a pointer.

## needBytesFromC

```vyrn
fn needBytesFromC(at: Int64, name: String) -> Array<UInt8>
```

`bytesFromC`, where the C function `name` promised text.

## needTextFromC

```vyrn
fn needTextFromC(at: Int64, name: String) -> String
```

`textFromC`, where the C function `name` promised text.
