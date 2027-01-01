# std/money

`Money`, an amount in a currency, as a message of `std/i18n` shows it with
`{$total :currency}`.

## Currency

```vyrn
type Currency = String where value =~ "[A-Z]{3}"
```

The three letters ISO 4217 gives a currency: `UAH`.

## Money

```vyrn
type Money = { amount: Decimal, currency: Currency }
```

An amount in a currency. Two of them have no `+`, because their currencies may
differ: add the amounts.

```vyrn
import { Money } from "std/money"
import { Decimal } from "std/decimal"

fn price(units: Int64) -> Money {
    return Money { amount: Decimal.of(units), currency: "UAH" }
}
```
