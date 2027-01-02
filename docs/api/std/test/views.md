# std/test/views

Tests of a view without a browser: show it, find its elements, click and type, and
read what it shows then.

```vyrn
import { assertEq } from "std/assert"
import { clickOn, countAll, showView, textOf, typeInto } from "std/test/views"
import { taskList } from "./tasks"

test "a new task joins the list" {
    showView(() -> taskList())
    typeInto("input[name=title]", "Milk")
    clickOn("button.add")
    assertEq(countAll("li"), 1)
    assertEq(textOf("li"), "Milk")
}
```

An event goes the way a browser's goes: `std/web/dom` runs the handlers from the element
outwards, then the view renders again. A click on a submit button sends its form, a
click on a checkbox turns it over, and a disabled control does nothing. What only a
browser has is not here: layout, focus, scripts, following a link, and the check of a
form's fields, so a form whose `required` field is empty is sent. Nor is the markup of a
`Raw`: its text is read, but no selector finds its elements.

A selector is CSS's: `button`, `#total`, `.row`, `[name=title]`, `ul > li`,
`form input` and a list of them joined by `,`. `button:has-text("Save")` is a button
whose text holds `Save`. A quoted value may hold any text but its quote. A function that
needs one element fails the test where the selector finds none or several.

## Element

```vyrn
type Element = { path: Array<Int64>, node: Html }
```

An element the view shows: where it is, as the child indexes from the root, and the
element with what it holds.

## showView

```vyrn
fn showView(view: consume fn() -> Html) -> Unit
```

Shows what `view` makes, and shows it anew after each event. What the test left in
the controls of an earlier view is gone, and so is its components' state.

## renderAgain

```vyrn
fn renderAgain() -> Unit
```

Shows the view anew, after the program's state changed without an event.

## screenHtml

```vyrn
fn screenHtml() -> String
```

The markup the view shows.

## findAll

```vyrn
fn findAll(selector: String) -> Array<Element>
```

Every element `selector` finds, in the order of the page.

## findOne

```vyrn
fn findOne(selector: String, callerLine: Int64) -> Element
```

The one element `selector` finds.

## countAll

```vyrn
fn countAll(selector: String) -> Int64
```

How many elements `selector` finds.

## textOf

```vyrn
fn textOf(selector: String, callerLine: Int64) -> String
```

The text in the one element `selector` finds.

## textsOf

```vyrn
fn textsOf(selector: String) -> Array<String>
```

The text of each element `selector` finds.

## attributeOf

```vyrn
fn attributeOf(selector: String, name: String, callerLine: Int64) -> Option<String>
```

The attribute `name` of the one element `selector` finds, or `None` where it has none.

## valueOf

```vyrn
fn valueOf(selector: String, callerLine: Int64) -> String
```

What the one control `selector` finds holds: what was typed or chosen, or else what
the view gave it.

## isChecked

```vyrn
fn isChecked(selector: String, callerLine: Int64) -> Bool
```

Whether the one checkbox or radio button `selector` finds is on.

## clickOn

```vyrn
fn clickOn(selector: String, callerLine: Int64) -> Unit
```

Clicks the one element `selector` finds.

## typeInto

```vyrn
fn typeInto(selector: String, value: String, callerLine: Int64) -> Unit
```

Makes `value` what the one control `selector` finds holds, as typing it or choosing
that option of a `select` does.

## pressKey

```vyrn
fn pressKey(selector: String, key: String, callerLine: Int64) -> Unit
```

Presses and releases `key`, a `KeyboardEvent.key` such as `"a"` or `"Escape"`, on the
one element `selector` finds. `Enter` in an `input` sends its form.

## sendForm

```vyrn
fn sendForm(selector: String, callerLine: Int64) -> Unit
```

Sends the one form `selector` finds, as its submit button does.

## fireOn

```vyrn
fn fireOn(selector: String, name: String, parts: Array<(String, String)>, callerLine: Int64) -> Unit
```

Fires the event `name` on the one element `selector` finds. `parts` are the fields the
handler reads, such as `[("clientX", "3")]`.
