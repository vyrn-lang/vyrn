---
title: "APIs"
description: "One module of functions as an RPC, REST, GraphQL and OpenAPI interface."
group: "The server"
order: 2
---

## Procedures {#procedures}

An API is a module of exported functions, each with one record as its parameter or with none:

[booksapi](../../guide/booksapi.vyrn)

The sections below generate four kinds of API from this file. In all of them, a request is checked against the parameter's type before the function is called.

## Typed calls {#rpc}

[std/rpc](/docs/std/rpc.html) generates a client function for each function of the module. The browser calls `byId`, and the server runs it:

[booksrpc](../../guide/booksrpc.vyrn)

```console
$ vyrn run site/guide/booksrpc.vyrn
book 1: Dune
no such book
```

A reply has three cases. `Done` contains the result, `Rejected` the problems of the request, and `Failed` means that no response arrived.

`rpcInProcess` calls the functions directly, for examples and tests. In a project, the server imports `rpcHandle` from `rpc("./server/api")`, which serves all modules of that directory. The browser program imports the functions from `client("../server/api")`, which contains the types and the calls and no code of the server.

## REST {#rest}

For clients that expect ordinary HTTP addresses, `std/http` assigns a method and a path to each function:

[booksrest](../../guide/booksrest.vyrn)

```console
$ vyrn run site/guide/booksrest.vyrn
GET /booksapi -> 200 {"books":[{"id":1,"title":"Dune"},{"id":2,"title":"Emma"}]}
GET /booksapi/2 -> 200 {"Ok":{"id":2,"title":"Emma"}}
GET /booksapi/9 -> 404 {"Err":"no such book"}
GET /booksapi/zero -> 422 {"issues":[{"key":"json.type","path":"id","message":"expected integer, found string"}]}
POST /booksapi -> 201 /booksapi/3{"id":3,"title":"Ulysses"}
POST /booksapi -> 422 {"issues":[{"key":"validate","path":"title","message":"validation failed for `Title`"}]}
```

Paths start with the name of the file. `{id}` is filled into the field `id` of the request, and a name that is not a field is a compile error. `cacheFor`, `notFoundWhen` and `createdAt` set headers and status codes. [std/http](/docs/std/http.html) lists the others.

## GraphQL {#graphql}

[booksgraphql](../../guide/booksgraphql.vyrn)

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

A function declared with `mut` becomes a mutation, and the others become queries. The schema is generated from the same types as the server.

## OpenAPI {#openapi}

[booksopenapi](../../guide/booksopenapi.vyrn)

The program prints an OpenAPI 3.1 document for the typed calls, with the rules of the types in its schemas. Tools for other languages can generate clients from it.
