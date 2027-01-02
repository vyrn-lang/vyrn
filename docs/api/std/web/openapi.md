# std/web/openapi

The procedures that `std/web/rpc` mounts as an OpenAPI 3.1 document.
`openapi(source)` takes what the server gives to `rpc` or `rpcServer`, and returns a
module exporting `openapiJson() -> String`:

```vyrn
import { openapi } from "std/web/openapi"
import { rpc } from "std/web/rpc"
import { rpcHandle } from rpc("./server/api")
import { openapiJson } from openapi("./server/api")
```

For an api directory, the paths are those of `rpc(dir)`, its `rpc.json` included:
`/_/books/add` is `add` of `server/api/books.vyrn`. For one module, they are those of
`rpcServer(module)`: `/rpc/add`.

The document holds one `POST` path per procedure in declaration
order, with a `200` response and the `422` Issues shape `std/web/rpc` returns, and
one `components/schemas` entry per type in the reachable closure and for
that 422, `RpcIssues`, sorted by name. Each schema body is a runtime `jsonSchema()` call, because
`moduleInterface` carries only a scalar's shallow bounds; each is a compile-time
constant, so the document is byte-stable. `std/json` writes it pretty-printed.
No callbacks, webhooks or auth schemes.

## openapi

```vyrn
fn openapi(source: String) -> Code
```
