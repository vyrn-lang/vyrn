# std/c

Text and pointers a C library hands back, for the code the compiler writes.

The compiler writes the calls of this module around a C declaration whose
signature says String, bytes or a C type, so no program imports it.

## textForC

```vyrn
fn textForC(s: String, name: String) -> Unit
```

Ends the program if `s`, an argument of the C function `name`, holds a NUL, because C
would stop reading there.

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

`at`, for a C function `name` that promises a pointer. NULL ends the program.

## needBytesFromC

```vyrn
fn needBytesFromC(at: Int64, name: String) -> Array<UInt8>
```

`bytesFromC`, for a C function `name` that promises text. NULL ends the program.

## needTextFromC

```vyrn
fn needTextFromC(at: Int64, name: String) -> String
```

`textFromC`, for a C function `name` that promises text. NULL ends the program.
