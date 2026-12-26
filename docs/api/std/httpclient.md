# std/httpclient

HTTP/1.1 requests over the sockets of `std/net` and `std/tls`: how
`std/fetch` sends one outside a page, where `std/httpclient.page` stands for
this module and asks the browser.

A connection whose response ended stays open for the next request to its
origin, for a minute at most. A server may close one at any moment, so a
connection is asked whether it is still open before it carries a request,
and a request that may be sent twice goes again on a new one where no byte
of an answer came (RFC 9110, section 9.2.2).

## exchange

```vyrn
fn exchange(method: String, url: String, headers: Array<Header>, body: Array<UInt8>) -> Result<Response, NoReply>
```

Sends the request once, on a connection that is open already where one is,
and waits for the whole response.
