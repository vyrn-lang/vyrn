---
title: "Call another server"
description: "Send HTTP requests with JSON, and stop waiting after a time limit."
group: "Files and network"
order: 2
---

## Read, send, give up {#fetch}

[howfetch](../../guide/howfetch.vyrn)

The program sends a note to [webnotes](/web/server.html#json) and reads the list back. Start that server first, and run the program in a second terminal:

```sh
vyrn serve site/guide/webnotes.vyrn
vyrn run site/guide/howfetch.vyrn
```

```text
added: 201
1 buy milk
```

`fetchText` sends a GET request and returns the body as text. `fetch` takes a request with a method, headers and a body. Its `Err` means that no usable response arrived, and its cases in [std/fetch](/docs/std/fetch.html) name the cause, such as `Unreachable` for a refused connection. A response with status 404 or 500 is an `Ok`, and `res.status` has the number. Up to twenty redirects are followed, and `fetchOnce` returns the first response instead.

`timeout(2000, ..)` cancels the request after two seconds and returns `None`.

To send many requests at once, see [Many tasks](/guide/tasks.html#many).
