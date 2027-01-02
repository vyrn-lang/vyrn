---
title: "Sockets"
description: "Talk to other programs over TCP, UDP, Unix sockets and TLS, for protocols that std does not have."
group: "Other systems"
order: 3
---

## Connect over TCP {#tcp}

For web requests, use [std/fetch](/howto/requests.html). `std/sockets` is for other protocols. This program contains a server that sends back what it receives, and a client:

[echo](../../guide/echo.vyrn)

1. `listener.accept()` Waits for a client to connect.
2. `client.read(1024)` Waits for the next bytes, at most 1,024 of them. The array is empty if the client sends no more.
3. `Listener.open("127.0.0.1", 0)` Port 0 takes any free port. `127.0.0.1` accepts clients on this machine only.
4. `fork answerOne` The server waits in a [task](/guide/tasks.html) of its own, while `main` continues as the client.

```console
$ vyrn run site/guide/echo.vyrn
the server sent back: hello
```

A connection closes when its variable goes out of scope.

## Read a whole message {#read}

One `write` can arrive in several pieces. These methods wait for the right amount:

| Method | Result |
| --- | --- |
| `read(most)` | the next bytes, as soon as some arrive |
| `readExactly(n)` | `n` bytes, or an error if the other side stops before |
| `readWithin(limit, most)` | `None` if nothing arrives in this time |

`directions()` splits a connection in two, and one task can then read while another writes.

## Encrypt the connection {#tls}

`TlsConnection` has the same methods, and encrypts what it sends:

[mail](../../guide/mail.vyrn)

1. `TlsConnection.open(` Checks that the certificate of the server is valid for this name.

Some protocols begin without encryption. `TlsConnection.over(connection, host, roots)` continues on a connection that is already open.

The check of the certificate cannot be turned off. For a server whose certificate your own authority signed, pass `Some(pem)` as `roots`, with the certificate of that authority in `pem`.

## Send single messages over UDP {#udp}

UDP sends separate messages with no connection. A message can be lost:

[udp](../../guide/udp.vyrn)

1. `inbox.port` The port that the system chose.
2. `receiveWithin(Duration.seconds(1))` Waits for at most a second, because the message may never arrive.

```console
$ vyrn run site/guide/udp.vyrn
21 degrees
done
```

## Programs on the same machine {#unix}

A Unix socket has a path and no port. Only programs on the same machine can reach it. Use `Listener.openPath("/run/shop.sock")` and `Connection.openPath("/run/shop.sock")`.

`lookupHost(name)` returns the addresses of a name.

A program in a browser cannot open sockets. It can use a [WebSocket](/web/live.html).
