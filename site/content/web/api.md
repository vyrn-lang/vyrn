---
title: "APIs"
description: "One module of functions as an RPC, REST, GraphQL and OpenAPI interface."
group: "The server"
order: 2
---

## Procedures {#procedures}

An API is a module of exported functions, each with one record as its parameter or with none:

[booksapi](../../guide/booksapi.vyrn)

1. `type BookId = Int64 where` A request with the number 0 is refused before `byId` runs.
2. `export fn list()` Reads. It takes no request.
3. `impl Failing for BookError` Each error says the status of its response. Typed calls and Connect use it.
4. `export mut fn add(` `mut` marks a function that changes something.

An error type without an `impl Failing` is a compile error where the module is served by `rpc`. The server answers `byId` for an unknown book with the status 404 and `{"Err":"no such book"}`, and the client gives the caller the same `Err`.

The sections below generate four kinds of API from this file. In all of them, a request is checked against the parameter's type before the function is called.

## Typed calls {#rpc}

[std/web/rpc](/docs/std/web/rpc.html) generates a client function for each function of the module. The browser calls `byId`, and the server runs it:

[booksrpc](../../guide/booksrpc.vyrn)

1. `from rpcInProcess(` Generates `byId` for the caller.
2. `Done(found)` The function ran, and this is its result.
3. `Rejected(issues)` The request broke a rule of its type.
4. `Failed(why)` No response arrived.

```console
$ vyrn run site/guide/booksrpc.vyrn
book 1: Dune
no such book
```

The example runs in one process, for tests. In a project, each side has its own import, and the functions are those of a directory:

```vyrn
// The server.
import { rpcHandle } from rpc("./server/api")

// The browser program. It contains no code of the server.
import { byId } from client("../server/api")
```

## REST {#rest}

For clients that expect ordinary HTTP addresses, `std/web/routes` assigns a method and a path to each function:

[booksrest](../../guide/booksrest.vyrn)

1. `GET(list("/")).cacheFor(Duration.seconds(10))` Paths start with the name of the module, here `/booksapi`. `cacheFor` sets a header.
2. `GET(byId("/{id}"))` `{id}` fills the field `id` of the request. A name that is not a field is a compile error.
3. `.createdAt(` Sets the status 201 and the address of the new book.

```console
$ vyrn run site/guide/booksrest.vyrn
GET /booksapi -> 200 {"books":[{"id":1,"title":"Dune"},{"id":2,"title":"Emma"}]}
GET /booksapi/2 -> 200 {"Ok":{"id":2,"title":"Emma"}}
GET /booksapi/9 -> 404 {"Err":"no such book"}
GET /booksapi/zero -> 422 {"issues":[{"path":"id","rule":"json.type","values":{},"text":"expected integer, found string"}]}
POST /booksapi -> 201 /booksapi/3{"id":3,"title":"Ulysses"}
POST /booksapi -> 422 {"issues":[{"path":"title","rule":"Title","values":{"minLength":1,"maxLength":60}}]}
```

[std/web/routes](/docs/std/web/routes.html) lists the other settings of a route.

## GraphQL {#graphql}

[booksgraphql](../../guide/booksgraphql.vyrn)

1. `from graphqlServer(` Answers queries.
2. `from sdl(` Returns the schema, which is generated from the same types.

```console
$ vyrn run site/guide/booksgraphql.vyrn
{"data":{"list":{"books":[{"title":"Dune"},{"title":"Emma"}]}}}
...
type Query {
  list: Shelf
  byId(input: ByIdReqInput!): Found
}
type Mutation {
  add(input: AddReqInput!): Book
}
...
```

A function declared with `mut` becomes a mutation, and the others become queries.

An operation that selects more than 1,000 fields is refused. `graphqlServer("./api", 200)` sets another limit.

## OpenAPI {#openapi}

[booksopenapi](../../guide/booksopenapi.vyrn)

The program prints an OpenAPI 3.1 document for the typed calls, with the rules of the types in its schemas. Tools for other languages can generate clients from it.

The document has the paths of the server that `rpc` or `rpcServer` generates from the same source:

| Source | Path of `add` |
| --- | --- |
| a directory, `openapi("./server/api")` | `/_/books/add` for `server/api/books.vyrn` |
| a module, `openapi("./booksapi")` | `/rpc/add` |
