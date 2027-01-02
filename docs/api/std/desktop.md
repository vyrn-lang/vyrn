# std/desktop

Shows a `.vyx` component in a window of its own. Vyrn draws it, without a browser.

```vyrn
import { app, readFonts } from "std/desktop"
import { el, text } from "std/html"

fn main() -> Int64 {
    let css = ["p { padding: 20px; color: navy }"]
    return await app("Hello", () -> el("p", [], [text("Hello from Vyrn")]), css, readFonts(["fonts/Inter.otf"]))
}
```

The view of a `.vyx` file goes in the same place: `components` of `std/vyx` makes a function of
each file in a directory, and `vyxCss` of their styles.

State, events, slots and `v-for` work as on a web page. Of CSS there is what `std/desktop/style`
reads. Pictures are PNG files, and `src` is a path from the folder the app runs in. Tables and
`v-html` are not there yet. `app` names whatever it cannot show on the standard error, and if
that is in the first view, it opens no window. An [`AppPage`](#apppage) is the same app without a window, so a test clicks and types in it and
compares its pixels.

## AppFont

```vyrn
type AppFont = { family: String, weight: Int64, font: Font }
```

A font of an app: the name `font-family` finds it by, and how bold it is.

## readFonts

```vyrn
fn readFonts(paths: Array<String>) -> Array<AppFont>
```

The fonts in the files `paths`, each of weight 400. A file that is not there or is no font is
left out and named on the standard error.

## AppPage

```vyrn
type AppPage = { sheet: Sheet, canvas: Canvas, fonts: Array<Weighted>, layout: PlacedView, screen: Screen, scale: Float64, over: Option<Array<Int64>>, focus: Option<Array<Int64>>, held: Option<Array<Int64>>, keys: Bool, muted: Bool, x: Float64, y: Float64, edit: Edit, written: Map<String, String>, marks: Map<String, String>, pictures: Map<String, Png>, sized: Map<String, Png>, menu: Option<Menu>, clipboard: String }
```

An app without a window: a view, where its elements stand, and what the user did to them.

### `muted: Bool`

Whether the letter of the last key is not written, because its `keydown` was prevented.

### `marks: Map<String, String>`

The names that `marked` gives the elements of the view, by their paths.

### `clipboard: String`

What a copy took last and a paste writes. [`app`](#app) keeps it equal to the system's.

## AppPage.of

```vyrn
fn AppPage.of(css: Array<String>, fonts: Array<AppFont> where value.length > 0) -> AppPage
```

A page with the rules of `css` and the fonts to write with, of which there is one at least.

## AppPage.refused

```vyrn
fn AppPage.refused(self: AppPage) -> Array<String>
```

What a window cannot show, a line for each: before the first `show` all such CSS of the rules, and
then what the elements shown so far have of it, and the elements themselves.

## AppPage.name

```vyrn
fn AppPage.name(self: AppPage, title: String, from: Int64) -> Int64
```

Prints what the app `title` cannot show, from line `from` of it on, and answers how many
lines there are.

## AppPage.picture

```vyrn
fn AppPage.picture(modify self: AppPage, name: String, picture: consume Png) -> Unit
```

Gives the page the picture that `src="\{name}"` of an `img` shows. [`app`](#app) reads it from the
file of that name.

## AppPage.missing

```vyrn
fn AppPage.missing(self: AppPage) -> Array<String>
```

The pictures that the view names and the page does not have.

## AppPage.resize

```vyrn
fn AppPage.resize(modify self: AppPage, wide: Float64, high: Float64, scale: Float64 = 1, dark: Bool = false) -> Unit
```

Gives the page the size of a window, in units of `scale` pixels, and says whether it is dark.

## AppPage.show

```vyrn
fn AppPage.show(modify self: AppPage, view: consume Html) -> Unit
```

Places `view`. Call it with a new view after each thing the user did.

## AppPage.carry

```vyrn
fn AppPage.carry(modify self: AppPage, view: Html) -> Unit
```

Takes what the user did to each element to where `view` has it.

## AppPage.place

```vyrn
fn AppPage.place(modify self: AppPage, view: Html) -> Unit
```

## AppPage.under

```vyrn
fn AppPage.under(self: AppPage) -> Option<Array<Int64>>
```

The element under the pointer.

## AppPage.boxAt

```vyrn
fn AppPage.boxAt(self: AppPage, path: Array<Int64>) -> Int64
```

The element at `path`, or -1.

## AppPage.attribute

```vyrn
fn AppPage.attribute(self: AppPage, b: Int64, name: String) -> Option<String>
```

## AppPage.kindOf

```vyrn
fn AppPage.kindOf(self: AppPage, b: Int64) -> String
```

## AppPage.writes

```vyrn
fn AppPage.writes(self: AppPage, b: Int64) -> Bool
```

Whether box `b` is a field to write in.

## AppPage.tall

```vyrn
fn AppPage.tall(self: AppPage, b: Int64) -> Bool
```

Whether box `b` is a field with several lines.

## AppPage.chosen

```vyrn
fn AppPage.chosen(self: AppPage, b: Int64) -> Int64
```

The option of the `select` in box `b` that is chosen: the view's, or the user's if the view
says nothing of it. It is -1 if there is none to choose.

## AppPage.valueOf

```vyrn
fn AppPage.valueOf(self: AppPage, b: Int64) -> String
```

The value of a field: the view's, or what was written in one the view says nothing of.

## AppPage.enabled

```vyrn
fn AppPage.enabled(self: AppPage, b: Int64) -> Bool
```

## AppPage.tabIndex

```vyrn
fn AppPage.tabIndex(self: AppPage, b: Int64) -> Option<Int64>
```

The place in the order of Tab that element `b` asks for. Tab passes by one below 0.

## AppPage.takesFocus

```vyrn
fn AppPage.takesFocus(self: AppPage, b: Int64) -> Bool
```

## AppPage.around

```vyrn
fn AppPage.around(self: AppPage, path: Array<Int64>, is: fn(AppPage, Int64) -> Bool) -> Int64
```

The element at or around `path` that `is` holds for, or -1.

## AppPage.focusOn

```vyrn
fn AppPage.focusOn(modify self: AppPage, path: Option<Array<Int64>>, keys: Bool) -> Unit
```

Gives the focus to `path`, or takes it from every element.

## AppPage.move

```vyrn
fn AppPage.move(modify self: AppPage, x: Float64, y: Float64) -> Bool
```

The pointer moved to a place in the window. It is true if that changed how the page looks.

## AppPage.shape

```vyrn
fn AppPage.shape(self: AppPage) -> String
```

The shape of the pointer where it is, by its name in CSS.

## AppPage.press

```vyrn
fn AppPage.press(modify self: AppPage, x: Float64, y: Float64) -> Unit
```

The main button of the pointer went down.

## AppPage.pointed

```vyrn
fn AppPage.pointed(self: AppPage) -> Array<(String, String)>
```

## AppPage.release

```vyrn
fn AppPage.release(modify self: AppPage, x: Float64, y: Float64) -> Unit
```

The main button went up. Over what it went down on, that is a click.

## AppPage.click

```vyrn
fn AppPage.click(modify self: AppPage, x: Float64, y: Float64) -> Unit
```

A press and a release at one place.

## AppPage.activate

```vyrn
fn AppPage.activate(modify self: AppPage, path: Array<Int64>, more: Array<(String, String)>) -> Unit
```

Clicks the element at `path`, then does what its kind does by itself.

## AppPage.submit

```vyrn
fn AppPage.submit(modify self: AppPage, path: Array<Int64>) -> Unit
```

Sends the form around `path`, if there is one.

## AppPage.scroll

```vyrn
fn AppPage.scroll(modify self: AppPage, down: Float64) -> Bool
```

The wheel turned by `down` units over the pointer. It is true if something scrolled.

## AppPage.scrolls

```vyrn
fn AppPage.scrolls(self: AppPage, b: Int64, down: Float64) -> Bool
```

Whether box `b` holds more in the direction of `down`.

## AppPage.write

```vyrn
fn AppPage.write(modify self: AppPage, said: String) -> Unit
```

Writes `said` where the caret is, over what is selected. It writes nothing if `said` is the
letter of a key whose `keydown` a handler prevented, as on a web page.

## AppPage.compose

```vyrn
fn AppPage.compose(modify self: AppPage, said: String) -> Unit
```

An input method shows `said` at the caret, not yet written.

## AppPage.tab

```vyrn
fn AppPage.tab(modify self: AppPage, by: Int64) -> Unit
```

The next element that takes the focus, in the order of the view.

## AppPage.reveal

```vyrn
fn AppPage.reveal(modify self: AppPage, b: Int64) -> Unit
```

Scrolls each element around box `b` so that the box is seen.

## AppPage.key

```vyrn
fn AppPage.key(modify self: AppPage, key: String, code: String = "", with: Modifiers = Modifiers { .. }, again: Bool = false) -> Unit
```

A key went down. Text it writes comes by `write`.

## AppPage.selected

```vyrn
fn AppPage.selected(self: AppPage) -> String
```

## AppPage.shown

```vyrn
fn AppPage.shown(self: AppPage, b: Int64, value: String) -> String
```

`value` as the field `b` shows it.

## AppPage.inside

```vyrn
fn AppPage.inside(self: AppPage, b: Int64) -> Area
```

The inside of field `b`.

## AppPage.rows

```vyrn
fn AppPage.rows(self: AppPage, b: Int64, text: String) -> Array<Line>
```

The lines of `text` in field `b`. A field of one line has one, as long as it is.

## AppPage.lineEnds

```vyrn
fn AppPage.lineEnds(self: AppPage, b: Int64, text: String, at: Int64) -> (Int64, Int64)
```

The first and the last place of the caret in the line of `text` that `at` is in.

## AppPage.spanned

```vyrn
fn AppPage.spanned(self: AppPage, b: Int64, text: String, from: Int64, to: Int64) -> Float64
```

How wide the text from `from` to `to` is in field `b`.

## AppPage.caretPlace

```vyrn
fn AppPage.caretPlace(self: AppPage, b: Int64) -> (Float64, Float64)
```

Where the caret stands from the start of the text of field `b`, and how far down its line is.

## AppPage.hidden

```vyrn
fn AppPage.hidden(self: AppPage, b: Int64) -> Float64
```

How much of what box `b` holds is above or below it, for the wheel.

## AppPage.follow

```vyrn
fn AppPage.follow(modify self: AppPage, b: Int64) -> Unit
```

Moves the text of field `b` by the least that shows the caret.

## AppPage.slid

```vyrn
fn AppPage.slid(self: AppPage, b: Int64) -> (Float64, Float64)
```

How far the text of field `b` is moved to the left and up.

## AppPage.caretAt

```vyrn
fn AppPage.caretAt(self: AppPage, b: Int64, x: Float64, y: Float64) -> Int64
```

The place in the text of field `b` that is nearest to a place in the window.

## AppPage.nearest

```vyrn
fn AppPage.nearest(self: AppPage, b: Int64, x: Float64, y: Float64) -> Int64
```

The place nearest to `x` in the line that is `y` below the top of the text of field `b`.

## AppPage.unfold

```vyrn
fn AppPage.unfold(modify self: AppPage, b: Int64) -> Unit
```

Opens the list of the `select` in box `b`.

## AppPage.choicesOf

```vyrn
fn AppPage.choicesOf(self: AppPage, menu: Menu) -> Int64
```

## AppPage.choiceHigh

```vyrn
fn AppPage.choiceHigh(self: AppPage, b: Int64) -> Float64
```

How high an option in the list of box `b` is.

## AppPage.menuArea

```vyrn
fn AppPage.menuArea(self: AppPage, menu: Menu) -> (Area, Int64)
```

Where an open list stands, and how many options it shows: below its field, or above it if
there is more room.

## AppPage.inMenu

```vyrn
fn AppPage.inMenu(self: AppPage, x: Float64, y: Float64) -> Bool
```

## AppPage.choiceAt

```vyrn
fn AppPage.choiceAt(self: AppPage, x: Float64, y: Float64) -> Int64
```

The option of the open list at a place, or -1. One that is off is no answer.

## AppPage.beside

```vyrn
fn AppPage.beside(self: AppPage, b: Int64, at: Int64, by: Int64) -> Int64
```

The next option from `at` on that can be chosen, or `at` if there is none.

## AppPage.choose

```vyrn
fn AppPage.choose(modify self: AppPage, i: Int64) -> Unit
```

Chooses option `i` of the open list and closes it.

## AppPage.pick

```vyrn
fn AppPage.pick(modify self: AppPage, b: Int64, i: Int64) -> Unit
```

Gives the `select` in box `b` the value of option `i`.

## AppPage.seek

```vyrn
fn AppPage.seek(modify self: AppPage, b: Int64, said: String) -> Unit
```

Goes to the next option of box `b` whose label starts with `said`.

## AppPage.point

```vyrn
fn AppPage.point(modify self: AppPage, i: Int64) -> Unit
```

Marks option `i` of the open list and scrolls to it.

## AppPage.menuKey

```vyrn
fn AppPage.menuKey(modify self: AppPage, key: String) -> Bool
```

What `key` does to the open list. It is false if the key goes on to the page.

## AppPage.choices

```vyrn
fn AppPage.choices(self: AppPage) -> Array<(String, Area)>
```

The options that an open list shows, and where each stands.

## AppPage.paint

```vyrn
fn AppPage.paint<D>(modify self: AppPage, dev: D) -> Array<UInt32>
```

The pixels of the page, each `0xRRGGBB`, in rows of `wide`.

## AppPage.wide

```vyrn
fn AppPage.wide(self: AppPage) -> Int64
```

How many pixels a row of `paint` has.

## AppPage.draw

```vyrn
fn AppPage.draw(modify self: AppPage, b: Int64, clip: Area, opacity: Float64) -> Unit
```

## AppPage.drawPicture

```vyrn
fn AppPage.drawPicture(modify self: AppPage, b: Int64, corner: Float64, opacity: Float64) -> Unit
```

Draws the picture of box `b` inside its border and its padding, as `object-fit` says.

## AppPage.drawField

```vyrn
fn AppPage.drawField(modify self: AppPage, b: Int64, opacity: Float64) -> Unit
```

## AppPage.drawChosen

```vyrn
fn AppPage.drawChosen(modify self: AppPage, b: Int64, opacity: Float64) -> Unit
```

Draws the chosen option of a `select` and the mark beside it.

## AppPage.drawMenu

```vyrn
fn AppPage.drawMenu(modify self: AppPage) -> Unit
```

Draws the open list over the page.

## AppPage.caret

```vyrn
fn AppPage.caret(self: AppPage) -> Option<Area>
```

Where the caret is, for an input method, or `None` if no field has the focus.

## AppPage.areas

```vyrn
fn AppPage.areas(self: AppPage) -> Array<(String, Area)>
```

Where each element stands, by its path from the root, such as `0.2`.

## AppPage.words

```vyrn
fn AppPage.words(self: AppPage) -> String
```

The text the page shows, in order, with a space between two pieces of it.

## AppPage.find

```vyrn
fn AppPage.find(self: AppPage, name: String) -> Option<Area>
```

Where the first element with `name` as its `id` or one of its classes stands.

## app

```vyrn
fn app(title: String, view: fn() -> Html, css: Array<String>, fonts: Array<AppFont>, wide: Int64 = 800, high: Int64 = 600) -> Int64
```

Opens a window titled `title` and shows `view` in it until the user closes it, anew after each
event and after each step of another task, such as one that a handler started with `fork`. A
task that still runs keeps the program after the window is closed. `app` does not hear what the
user does in another window of the program. The exit code is what it answers: 0, or 1 after a
line on what is wrong. What a later view has that a window cannot show is named too, and the app
goes on.
