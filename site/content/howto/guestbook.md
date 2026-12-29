---
title: "A guest book on the web"
description: "A small website with a form, checked input and a file that stores the entries."
group: "Projects"
order: 3
---

## What is kept {#entries}

[guestentries](../../guide/guestentries.vyrn)

1. `value.byteLength <= 40` The limits are part of the types.
2. `fromJson<Array<Entry>>(s)` They are checked when the file is read, for entries added by hand too.
3. `writeAtomic(` Replaces the file in one step.

If the file is missing or damaged, the list is empty and the next entry overwrites the file. The [to-do list](/howto/todo.html) shows how to stop at a damaged file.

## The page {#page}

[guestpage](../../guide/guestpage.vyrn)

1. `text("\{e.words}")` Escapes its argument. A message that contains `<script>` is displayed as text.
2. `document("Guest book"` Adds the head and the doctype.
3. `test "what a visitor` Checks the escaping.

## The server {#server}

[guestbook](../../guide/guestbook.vyrn)

1. `Author?(form.field("name")` This is `None` if the name is empty or too long. The page is then sent again with a message.
2. `Response.text(303` The browser loads the page again with a GET request. Reloading it does not send the form a second time.
3. `match formOf(req)` Reads the fields of the form.

## Run it {#run}

```sh
vyrn serve site/guide/guestbook.vyrn
```

Open `http://localhost:8080`. The entries are saved in `guestbook.json` in the current directory.

## Go on {#more}

- Remember the visitor's name in a [cookie](/web/server.html#cookies).
- Show new entries to other visitors with [live updates](/web/live.html).
- Write the page as a [Vyx component](/vyx/files.html).
