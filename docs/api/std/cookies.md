# std/cookies

Cookies: the ones a request sends, and the `Set-Cookie` line of a response.

```vyrn
import { Request, Response } from "std/message"
import { cookie, cookies } from "std/cookies"

fn handle(req: Request) -> Response {
    let sent = cookies(req)
    if let Some(session) = sent["session"] {
        return Response.text(200, "text/plain", "hello again, \{session}")
    }
    let fresh = cookie("session", "a1b2").lasting(3600)
    return Response.text(200, "text/plain", "hello").with("Set-Cookie", fresh.line())
}
```

## CookieValue

```vyrn
type CookieValue = String where isCookieValue(..)
```

A cookie's value as RFC 6265 allows it: no control character, space, quote,
comma, semicolon, backslash or byte past ASCII. `std/codecs`' `urlEncode`
makes one of any text.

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

Which requests from another site send a cookie: none, a followed link
alone, or all of them. A browser takes the last only where the cookie is
`Secure`, so its line always says so.

## Cookie

```vyrn
type Cookie = { name: HeaderName, value: CookieValue, path: CookieScope, domain: CookieScope, maxAge: Option<Int64>, httpOnly: Bool, secure: Bool, sameSite: SameSite }
```

A cookie a response sets. An empty `domain` is the host that sets it alone,
and a `maxAge` of `None` ends it with the browser's session.

## cookie

```vyrn
fn cookie(name: HeaderName, value: CookieValue) -> Cookie
```

The cookie `name` for every path of this host, until the browser's session
ends. No script reads it, only HTTPS and `localhost` carry it, and another
site's request sends it where the user follows a link alone. Set a field
for anything else.

## Cookie.lasting

```vyrn
fn Cookie.lasting(consume self: Cookie, seconds: Int64) -> Cookie
```

This cookie, kept for `seconds`; 0 removes the one the browser holds.

## Cookie.line

```vyrn
fn Cookie.line(self: Cookie) -> HeaderValue
```

The value of the `Set-Cookie` header line that sets this cookie.

## cookies

```vyrn
fn cookies(req: Request) -> Map<String, String>
```

The cookies `req` sends, each value as it was sent. Where a name repeats,
the first one stands: a browser sends the cookie of the longest path first.
