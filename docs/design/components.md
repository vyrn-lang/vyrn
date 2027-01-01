# Component library: headless primitives and a styled layer in Vyx

The goal is what Reka UI v3 and Nuxt UI offer Vue, written in `.vyx`, with the faults their issue trackers, `nuxt/hints` and `html-validate` report refused at compile time where the source decides them.

## What the survey found

| Source | Fault | Answer here |
|---|---|---|
| reka-ui #2721 | v3 normalizes `data-state`, reasons for a change, one value model for Select and Combobox, exit by CSS transition, generated ids | One contract for every primitive, stated below |
| reka-ui #2922, #1280 | `aria-hidden` set on a tree that keeps focus | A modal is `<dialog>` opened with `showModal`; the browser makes the rest inert |
| reka-ui #1540, #1923, #1670 | `pointer-events: none` left on `body`, scroll lock jumps | No style is written on `body` |
| reka-ui #2211, #2212 | Focus does not return to the trigger | `<dialog>` and `popover` return it |
| reka-ui #2732 | Inline styles break a strict content security policy | No primitive writes an inline style |
| reka-ui #3010, nuxt-ui #4378 | A floating panel is off screen or lags a scroll | CSS anchor positioning, which runs in layout |
| reka-ui #808, #2595, nuxt-ui #6296 | The whole library loads for one component | A page links only the components it calls |
| nuxt-ui #5529 | Server and client render different ids | An id is a prop or derived from one, never counted |
| nuxt-ui #5115 | A handler's argument has another type than its form's | Handlers are checked against the event they bind |
| nuxt/hints, html-validate | Invalid nesting, repeated ids, missing names, checked on a rendered page while developing | `std/vyx/hints` checks the composed tree at every build |

## Decisions

1. **Native first.** A primitive uses the element the browser already gives behaviour: `<details>`, `<dialog>`, `popover`, invoker commands, anchor positioning, native inputs. A script is written only for what no native element does. As of 2026-12-24 `focusgroup` and `interestfor` ship in Chrome only, so arrow keys in a composite widget need a script.
2. **The server's HTML works alone.** Disclosure, tabs, menus and dialogs open with no script loaded.
3. **One runtime, keyed on attributes.** `web/vyrn-ui.js` reads what the markup states, such as `role="tablist"`, and names no component.
4. **HTML's facts are data.** `std/html/specification.json` holds elements, attributes and content models, and `std/vyx/hints` judges by it.
5. **Composition is what gets checked.** A nesting fault exists between two files that are both valid alone, so the check replaces each component call by its template and reports in the file that joins the two.
6. **A variant is data.** A theme file names the axes, such as `color`, and the properties each value sets. `std/theme` writes a type per axis, so a misspelled variant does not compile, and computes the contrast of the pairs the file states, over every combination and both colour schemes.
7. **State has one spelling.** A primitive shows its state as an attribute the browser sets, such as `open` or `aria-expanded`, and as `data-state` only where no native attribute exists.

8. **A tab is a link.** `<Tabs>` writes each tab as a link to its pane, and CSS shows the pane the address names, or the first. The script turns the links into the tab pattern, with arrow keys and no history entry.

9. **A field per kind of value.** A number, a date, a time and a colour each have a component, since each takes its own bounds and its own text form. A bound on a text field, or a date in another form, does not compile.
10. **A tip belongs to its button.** `<TipButton>` writes both, so no tip is left that no element names. CSS shows it, and the script adds Escape.

11. **A picker is radios or checkboxes with a search over them.** `<Picker>` has no combobox role: its choices are the form's own controls in a popover, so they are sent, reset and read with no script, and the search only hides those that do not match. `data-filter` works on any list of controls.

12. **A message is in the page before it is shown.** `<Toast>` is markup with `hidden`, so its text is checked and translated as any other, and `--show` on a button, `open` from the server or a client program shows it. No function takes a text and builds a message.

13. **A calendar fills date fields and holds no value.** The fields carry the value, the bounds and the validity, and work alone. `vyrn-ui.js` writes the month, since the names and the first day of the week are the browser's data for the page's `lang`.

14. **A shortcut belongs to a button.** `shortcut` writes `aria-keyshortcuts`, which the script reads, so what a screen reader says and what the keys do are one fact, and touch has the button. Its type demands Control, Alt or Meta, as WCAG 2.1.4 does.

15. **A command palette is a dialog with a search over links and buttons.** It has the search of `<Picker>` and no list of commands in a script, so its commands are checked, translated and followed as any link.

16. **A code is one field.** `<PinInput>` draws its boxes behind one `<input>`. A field per digit needs a script for paste, for Backspace and for a code from a message, and has as many names to read.

17. **Tags are one text with commas.** `<TagsInput>` keeps them in the field the form sends, and the script draws the list from it, so the server reads one form with a script and without.

18. **A website's navigation is no menu.** `<NavMenu>` is a list of links with popovers, worked by Tab, as the ARIA guide asks for links. `<Menubar>` has the roles and keys of a program, and takes the items of `<Menu>`.

19. **A tree of choices is checkboxes in `<details>`.** `<CheckTree>` has no tree role: each row is a control that a form sends and a screen reader knows. A group's own box is a shortcut over its rows, so the server never reads a group.

20. **Nothing moves by itself.** `<Carousel>` has no timer, so it needs no pause button.

## Limits of the platform layer

- `.vyx` state in a `let mut` is shared by every copy of a component.
- The DOM differ removes an attribute that a script or the browser set when another attribute of the same element changes. A primitive keeps the attributes of `<details>` and `<dialog>` constant and puts a changing class on a child.
- `std/uikit` reads its own `ui.json`. A project with other colours copies the folder.
- A kit's `vyxCss()` holds the rules of all its components, so a page that calls one ships the rules of the others.

- `<Combobox>` is a text field with a `<datalist>`, so its list has the browser's look and no icons or groups.
- `<Picker>` and `<TagsInput>` have no `required`: a browser cannot show its message on a control in a closed panel, and then holds the form back without a word.

- A `<Toast>` shown while a modal dialog is open is read out, and cannot be clicked until the dialog closes.

- `<ContextMenu>` has no long press in Safari on iOS, which sends no `contextmenu` event.

- `<Splitter>` starts at one of five shares, since a primitive writes no inline style, and forgets where the reader put it.

- No component moves rows by drag and drop, or renames them in place.

- `<Calendar>` shows one month, and only the Gregorian calendar.

## Slices

1. HTML's facts as data, and nesting and ids checked across components.
2. Component calls: a prop with a default, a bound attribute that can be absent (`Bool`, `Option<String>`), named slots, a class passed to the root element, components shared between folders.
3. Primitives, in the order the website needs them: disclosure, tabs, code block with a copy button, breadcrumb, tree, pager, page contents, menu, dialog, theme switch, radio group.
4. The styled layer: variants from a theme file, then the Nuxt UI families in batches. A styled component with behaviour wraps the headless one, as `<base.Dialog>`, and copies none of its markup.
5. Tests in a browser: `web/test/components.test.mjs` holds what assistive technology reads of each component, the keyboard, the contrast in both colour schemes, and what works without a script.
6. A documentation page per component, under `site/content/vyx/`. Its tables are read from the components' files, where a `///` line above a prop says what it is.
