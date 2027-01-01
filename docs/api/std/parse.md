# std/parse

`Parse`, the protocol of a type a text can write: a command line option,
a part of a page's address.

The numbers, `Bool` and `String` implement it. A type of your own does with
an `impl`, and is then an option of `std/cli` and a route parameter of
`std/web/pages`:

```vyrn
impl Parse for Level {
    fn parse(s: String) -> Option<Level> {
        return if s == "low" { Some(Low) } else if s == "high" { Some(High) } else { None }
    }
    fn expects() -> String {
        return "`low` or `high`"
    }
}
```

## Parse

```vyrn
protocol Parse { fn parse(s: String) -> Option<Self>; fn expects() -> String }
```

### `fn parse(s: String) -> Option<Self>`

The value `s` writes, all of it; `None` for any other text.

### `fn expects() -> String`

What `parse` takes, as a refusal names it after "expects": `a whole number`.
