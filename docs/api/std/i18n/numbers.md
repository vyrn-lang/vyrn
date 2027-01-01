# std/i18n/numbers

Numbers as a language writes them: what a module of `std/i18n` calls for a
`:number`, `:integer`, `:percent` or `:currency` of a message.

A number is rounded and grouped as text, so a `Decimal` of any length is shown
exactly. The signs and the sizes come from the module, which holds those of its
own languages alone. A message reads a number through `Figures` and a price through
`Priced` (`std/i18n/message-values`).

_No exported declarations._
