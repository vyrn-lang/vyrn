---
title: "A guest book on the web"
description: "A page with a form, checked input, and a file that keeps the entries."
group: "Projects"
order: 3
---

## What is kept {#entries}

[guestentries](../../guide/guestentries.vyrn)

The rules stand on the types. A file edited by hand is checked by them too, when `fromJson` reads it.

If the file is missing or damaged, `loadFileOr` returns an empty book, and the next entry overwrites the file. To keep a damaged file, use `loadFile` as the [to-do list](/howto/todo.html) does.

## The page {#page}

[guestpage](../../guide/guestpage.vyrn)

`text` escapes what a visitor wrote, so a `<script>` in a message is shown and does not run. The test keeps it so.

## The form {#form}

A browser sends a form as one line, with `+` for a space.

[guestform](../../guide/guestform.vyrn)

## The server {#server}

[guestbook](../../guide/guestbook.vyrn)

`Author?(..)` turns the text into an `Author`, or gives `None`. An `Entry` takes only an `Author`, so an unchecked name cannot be saved.

After a new entry the server answers 303. The browser then loads the page again, and a reload does not send the form twice.

## Run it {#run}

```sh
vyrn serve site/guide/guestbook.vyrn
```

Open `http://localhost:8080`. The entries are in `guestbook.json`.

## Go on {#more}

- Remember the visitor's name with a [cookie](/web/server.html#cookies).
- Show new entries without a reload with [live updates](/web/live.html).
- Write the page as a [Vyx component](/vyx/files.html).
