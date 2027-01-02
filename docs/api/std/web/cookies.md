# std/web/cookies

Cookies: the ones a request sends, and the `Set-Cookie` line of a response.

```vyrn
import { Request, Response } from "std/http"
import { cookie, cookies } from "std/web/cookies"

fn handle(req: Request) -> Response {
    let sent = cookies(req)
    if let Some(session) = sent["session"] {
        return Response.text(200, "text/plain", "hello again, \{session}")
    }
    let fresh = cookie("session", "a1b2").lasting(Duration.hours(1))
    return Response.text(200, "text/plain", "hello").with("Set-Cookie", fresh.line())
}
```

## CookieValue

```vyrn
type CookieValue = String where isCookieValue(..)
```

A cookie's value as RFC 6265 allows it: no control character, space, quote,
comma, semicolon, backslash or byte past ASCII, but for a pair of quotes around it.
`std/encoding`'s `urlEncode` makes one of any text. A browser may send a text that
is none, so a handler that sets what came asks `CookieValue?(text)` first.

## CookieScope

```vyrn
type CookieScope = String where isCookieScope(..)
```

The `Path` or `Domain` of a cookie: text no `;` or line end cuts short.

## SameSiteOnly

```vyrn
type SameSiteOnly = {  }
```

## LinksToo

```vyrn
type LinksToo = {  }
```

## CrossSite

```vyrn
type CrossSite = {  }
```

## SameSite

```vyrn
type SameSite = SameSiteOnly | LinksToo | CrossSite
```

Which requests from another site send a cookie: none, only a followed link, or all of
them. A browser takes the last only if the cookie is
`Secure`, so its line always says so.

## Cookie

```vyrn
type Cookie = { name: HeaderName, value: CookieValue, path: CookieScope, domain: CookieScope, maxAge: Option<Duration>, httpOnly: Bool, secure: Bool, sameSite: SameSite }
```

A cookie a response sets. If `domain` is empty, only the host that set the cookie gets
it, and a `maxAge` of `None` ends it with the browser's session.

## cookie

```vyrn
fn cookie(name: HeaderName, value: CookieValue) -> Cookie
```

The cookie `name` for every path of this host, until the browser's session
ends. No script reads it, only HTTPS and `localhost` carry it, and a request from
another site sends it only when the user follows a link. Set a field
for anything else.

## Cookie.lasting

```vyrn
fn Cookie.lasting(consume self: Cookie, time: Duration) -> Cookie
```

This cookie, kept for `time`, rounded up to a second; no time at all removes the one
the browser holds.

## Cookie.line

```vyrn
fn Cookie.line(self: Cookie) -> HeaderValue
```

The value of the `Set-Cookie` header line that sets this cookie.

## cookies

```vyrn
fn cookies(req: Request) -> Map<String, String>
```

The cookies `req` sends, each value as it was sent. If a name repeats,
the first one stands: a browser sends the cookie of the longest path first.
