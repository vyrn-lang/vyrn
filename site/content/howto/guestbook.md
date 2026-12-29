---
title: "A guest book on the web"
description: "A small website with a form, checked input and a file that stores the entries."
group: "Projects"
order: 3
---

## What is kept {#entries}

[guestentries](../../guide/guestentries.vyrn)

The limits on length are part of the types `Author` and `Words`. `fromJson` applies them when the file is read, and entries added to it by hand are checked too.

If the file is missing or damaged, `loadFileOr` returns an empty list, and the next entry overwrites the file. The [to-do list](/howto/todo.html) shows how to stop at a damaged file.

## The page {#page}

[guestpage](../../guide/guestpage.vyrn)

`text` escapes its argument. A message that contains `<script>` is displayed as text, and the test checks this.

## The server {#server}

[guestbook](../../guide/guestbook.vyrn)

`formOf` reads the fields of the form from the request. `Author?(..)` is `None` for a name that is empty or too long, and the page is then sent again with a message.

After saving, the server sends status 303 with `Location: /`. The browser loads the page with a GET request, and reloading it does not send the form a second time.

## Run it {#run}

```sh
vyrn serve site/guide/guestbook.vyrn
```

Open `http://localhost:8080`. The entries are saved in `guestbook.json` in the current directory.

## Go on {#more}

- Remember the visitor's name in a [cookie](/web/server.html#cookies).
- Show new entries to other visitors with [live updates](/web/live.html).
- Write the page as a [Vyx component](/vyx/files.html).
