---
title: "APIs"
description: "Write plain functions once, and offer them as typed calls, REST, GraphQL and OpenAPI."
group: "The server"
order: 2
---

## Procedures {#procedures}

An API starts as a module of ordinary functions. Each takes one record or nothing.

[booksapi](../../guide/booksapi.vyrn)

The sections below make four kinds of API from this one file. In each, a request is checked against the types first, so a bad one never reaches your function.

## Typed calls {#rpc}

[std/rpc](/docs/std/rpc.html) writes both ends of a call. The browser calls a function, and the server runs it.

[booksrpc](../../guide/booksrpc.vyrn)

```console
$ vyrn run site/guide/booksrpc.vyrn
book 1: Dune
no such book
```

An answer is one of three. `Done` holds the result, `Rejected` lists what was wrong with the request, and `Failed` says that no answer came.

This program uses `rpcInProcess`, which calls the function directly and suits tests. In a project:

- the server imports `rpcHandle` from `rpc("./server/api")`, which mounts every module of that directory.
- the browser imports the functions from `client("../server/api")`. It gets the types and the calls, and none of the server's code.

## REST {#rest}

When other people call your API, you choose the addresses:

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

The start of the address is the file's name. `{id}` must be a field of the request, so a misspelled one does not compile. `cacheFor`, `etag`, `createdAt` and `notFoundWhen` set the headers and the status. [std/http](/docs/std/http.html) lists them all.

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

A `mut fn` becomes a mutation and every other function a query. The server and the schema come from the same types, so they agree.

## OpenAPI {#openapi}

`openapi("./booksapi")` from [std/openapi](/docs/std/openapi.html) writes an OpenAPI 3.1 document for the typed calls, with every rule of the types in its schemas. Tools for other languages can read it.

[booksopenapi](../../guide/booksopenapi.vyrn)
