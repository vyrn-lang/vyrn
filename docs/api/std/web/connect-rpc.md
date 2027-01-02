# std/web/connect-rpc

Connect wire compatibility as a library, built on
generator imports. `connectServer` emits the `connectHandle` router
and `connectClient` the in-Vyrn caller, for Connect's unary JSON flavor over
HTTP/1 only: no gRPC, streaming, GET flavor or compression.

A call is a `POST` to the contract's name and the procedure's:

```http
POST /shop.addToCart
Content-Type: application/json

{ "book": 7 }
```

A refused argument is answered with status 400 and this body:

```json
{
  "code": "invalid_argument",
  "message": "request validation failed",
  "details": [
    { "rule": "json.type", "path": "book", "message": "expected integer, found string" }
  ]
}
```

Wire semantics:
  - success: 200, body `toJson(result)`;
  - a `fromJson` failure: 400, `code: "invalid_argument"`, every Issue in `details`;
  - an unknown procedure under the service prefix: 501 `unimplemented`;
  - a known procedure with a non-POST method: 405, as `std/web/rpc` does;
  - an `Err` from a `Result` procedure: the status its type gives by `Failing` of std/http,
    Connect's `code` for that status, the error as it prints for `message`, and the encoded
    error in `error`, which `connectClient` reads and other clients ignore.

## connectServer

```vyrn
fn connectServer(contract: String) -> Code
```

Emits a module exposing `connectHandle(req: Request) -> Option<Response>`.
The generator and its module link into one flat namespace, so the generator
cannot itself be named `connectHandle` (as `rpcServer` emits `rpcHandle`).

## connectClient

```vyrn
fn connectClient(contract: String) -> Code
```

Emits the client: the contract's type declarations, one stub per procedure
over one `vyrnConnectCall` extern, and one completion per procedure. The user
writes only `fn onGetBook(id: Int64, res: Validation<T>)`.
