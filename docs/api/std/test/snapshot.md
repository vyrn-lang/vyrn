# std/test/snapshot

Compares a test's text with the one a file keeps, and shows what changed.

```vyrn
import { toHtmlString } from "std/html"
import { assertSnapshot } from "std/test/snapshot"
import { cartPage } from "./shop"

test "the cart page" {
    assertSnapshot("cart.html", toHtmlString(cartPage([])))
}
```

Each snapshot is a file of its own: the one above, in `shop.vyrn`, is
`snapshots/shop/cart.html` beside it. The first run writes it. Commit it, and a
later run fails when the text differs. `vyrn test --update` keeps the new texts and
removes the files no test reads any more. Where the variable `CI` is set, a missing
file fails instead of being written, because nobody would commit it.

## assertSnapshot

```vyrn
fn assertSnapshot(name: String, text: String, callerLine: Int64) -> Unit
```

Fails unless `text` is what the snapshot `name` holds. `name` is a file name, such as
`"menu.txt"`, or a path under the snapshots, such as `"menu/open.txt"`.
