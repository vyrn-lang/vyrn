# std/web/csrf

CSRF tokens: proof that a form or a request came from a page this server
wrote for this session.

```vyrn
import { CsrfKey, csrfToken, csrfValid } from "std/web/csrf"
import { randomBytes } from "std/crypto"

let KEY: CsrfKey = randomBytes(32)

fn form(session: String) -> String {
    return "<input type=hidden name=csrf value=\{csrfToken(KEY, session, Duration.hours(1))}>"
}

fn accepted(session: String, sent: String) -> Bool {
    return csrfValid(KEY, session, sent)
}
```

The server stores nothing: a token carries its end and an HMAC over that end
and the session. Servers that share the work share the key, and a new key
ends every token.

## CsrfKey

```vyrn
type CsrfKey = Array<UInt8> where value.length >= 32
```

The secret tokens are signed with. A short one could be guessed from a
token, and an empty one is what a missing setting gives.

## csrfToken

```vyrn
fn csrfToken(key: CsrfKey, session: String, time: Duration) -> String
```

A token for `session`, valid for `time`. `session` is what names the
user's session on every request, such as the session cookie's value. Give no token to a
visitor without a session: one for `""`, or for any text that two visitors share, lets
each of them send a form as the other. The token's characters are letters, digits, `-` and `_`, so it needs no escape in HTML
or a URL.

## csrfValid

```vyrn
fn csrfValid(key: CsrfKey, session: String, token: String) -> Bool
```

Whether `token` is one `csrfToken` made with `key` for `session` and its time
has not run out. An empty `session` has no valid token: it names every visitor
without a session, so one visitor's token would serve for all.
