---
title: "Call another server"
description: "Send HTTP requests with JSON, and stop waiting after a time limit."
group: "Files and network"
order: 2
---

## Read, send, give up {#fetch}

The program sends a note to a server and reads the list back:

[howfetch](../../guide/howfetch.vyrn)

1. `await fetchText(` Sends a GET request and returns the body as text, in the encoding that the response names.
2. `let req = FetchRequest` A request with a method, headers and a body.
3. `Ok(res) => res.status` Any response is an `Ok`, also one with status 404 or 500.
4. `Err(_) => 0` No response arrived. The cases of [std/fetch](/docs/std/fetch.html) name the cause.
5. `await timeout(` Cancels the request after two seconds and returns `None`.

Start [webnotes](/web/server.html#json), and run the program in a second terminal:

```sh
vyrn serve site/guide/webnotes.vyrn
vyrn run site/guide/howfetch.vyrn
```

```text
added: 201
1 buy milk
```

A response body above 64 MiB is the error `BodyTooLarge`. To accept 1 GiB, call `fetch(req, most: 1 << 30)`. The other functions take the same argument.

Up to twenty redirects are followed. `fetchOnce` returns the first response instead. To send many requests at once, see [Many tasks](/guide/tasks.html#many).
