# std/web/rpc

Typed RPC as a library, built on generator imports.
A procedure is an exported function of a procedure module with at
most one parameter and both ends serializable (the `Api` contract plus
`rpcWhyNotSerializable`); anything else fails the load at the generator call.

- Directory forms: `rpc(dir)` mounts every module under an api
  directory at a path derived from the module path and the export name;
  `client(dir)` and `clientInProcess(dir)` emit the calling side.
- Single-module forms: `rpcServer`, `rpcClient` and `rpcInProcess`.

An answer is a 200 with the result, or a 204 if there is none. An `Err` is sent with the
status its type gives by `Failing` of std/http, and its body is `{"Err":..}`. A request
that breaks a rule is a 422 with the issues.

Inspect a generated module with `vyrn emit-gen <file>`, the derived table
with `vyrn routes <file>`.

## validateContract

```vyrn
fn validateContract(iface: ModuleInterface) -> Option<Code>
```

The first objection to `iface` as a procedure module, or `None`: the `Api`
contract, then serializability. A `gen fn`, because `contractOf` has no
runtime lowering. Exported for `std/web/routes`'s REST projection and
`std/web/graphql`'s executor, which publish the same procedures under the same rule.

## rpcServer

```vyrn
fn rpcServer(contract: String) -> Code
```

Emits a module that imports the contract's procedures and exposes
`rpcHandle(req: Request) -> Option<Response>`.

## rpcClient

```vyrn
fn rpcClient(contract: String) -> Code
```

Emits the client: the contract's type declarations, one stub per procedure
over one `vyrnRpcCall` extern, and one completion per procedure. The caller
passes the callback inline: `createPaste(req, |res| match res { .. })`.

## rpcInProcess

```vyrn
fn rpcInProcess(contract: String) -> Code
```

Emits the deterministic test and SSR flavor: a stub per procedure under the
same name the wire client exposes, running the real procedure synchronously
through its `__real` import alias.

## rpc

```vyrn
fn rpc(dir: String) -> Code
```

Mounts every procedure module under `dir` at its derived path. Two procedures
deriving one path fail the build naming both.

## client

```vyrn
fn client(dir: String) -> Code
```

The calling side of an api directory. It reads interfaces, re-emits types and
never imports an api module, so no procedure body reaches a client bundle.

## clientInProcess

```vyrn
fn clientInProcess(dir: String) -> Code
```

`client(dir)` with direct dispatch. A separate generator, because a generator
cannot see its importer's audience; the stubs share names, so a composition
root swaps one import line.
