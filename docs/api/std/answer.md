# std/answer

The stream a handler answers a request with: `serveStream` hands it over, and
`std/serve` writes it to the client.

## answerBegin

```vyrn
fn answerBegin(id: Int64) -> Unit
```

The running task answers request `id`: `std/serve` calls it before the
handler.

## answerStreams

```vyrn
fn answerStreams(id: Int64) -> Bool
```

Whether the handler of request `id` gave a stream.

## answerNext

```vyrn
fn answerNext(id: Int64) -> Option<String>
```

The next frame of request `id`'s stream, or `None` at its end.

## answerEnd

```vyrn
fn answerEnd(id: Int64) -> Unit
```

Request `id` is answered: closes the stream its handler gave.

## serveStream

```vyrn
fn serveStream(s: consume Stream<String>) -> Unit
```

Answers the request the running handler was called for with `s`: the server
writes the head of the handler's response, then each frame as `s` yields it,
and closes `s` at its end or the first time a write fails, which is how it
learns that the client left. Outside a handler, or for a second stream of
one request, it traps. `std/http`'s `sse` is the one to call.
