# std/i18n/message-values

What a number or a price is to the message that shows it: the protocols behind a
`:number` and a `:currency` of `std/i18n`.

The number types of the language implement `Figures`, and so do `Decimal` and
`BigInt`. `Money` (`std/money`) implements `Priced`.

## Figures

```vyrn
protocol Figures { fn figures(self) -> String }
```

A number a message can show.

```vyrn
import { Figures } from "std/i18n/message-values"

type Cents = { value: Int64 }

impl Figures for Cents {
    fn figures(self) -> String {
        return (Float64(self.value) / 100.0).toString()
    }
}
```

### `fn figures(self) -> String`

The number in digits, `-1234.5`, with an exponent or without. An exponent past 9999
is shown as an infinity, and one below -9999 as zero.

## Priced

```vyrn
protocol Priced { fn amount(self) -> String; fn currency(self) -> String }
```

An amount of money a message can show: `Money` (`std/money`), or a program's own.

### `fn amount(self) -> String`

How much, as `Figures` writes a number.

### `fn currency(self) -> String`

The currency's three letters: `UAH`.
