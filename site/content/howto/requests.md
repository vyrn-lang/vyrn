---
title: "Call another server"
description: "Get JSON, send JSON, and give up when the answer takes too long."
group: "Files and network"
order: 2
---

## Read, send, give up {#fetch}

This program talks to [webnotes](/web/server.html#json), the server of another page.

[howfetch](../../guide/howfetch.vyrn)

Start the server, then run the program in a second terminal:

```sh
vyrn serve site/guide/webnotes.vyrn
vyrn run site/guide/howfetch.vyrn
```

It prints `added: 201` and `1 buy milk`.

- `fromJson` checks the answer against the type, so a server that changed its format gives `Invalid` and not a wrong value.
- `timeout` ends the request where it waits, and gives `None`.
- `fetch` does not treat a 404 as an error. Read `res.status`.
- To send many requests at once, see [Many tasks](/guide/tasks.html#many).
