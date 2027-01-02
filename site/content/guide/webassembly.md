---
title: "WebAssembly"
description: "Build a module, load it in a web page, and call functions between Vyrn and JavaScript."
group: "Other systems"
order: 11
---

## Build a module {#build}

```sh
vyrn build area.vyrn --target wasm -o area.wasm
```

This needs no other tool. For a whole website in Vyrn, see [Pages and routes](/web/pages.html), which loads its modules itself.

## Call Vyrn from JavaScript {#export}

`export extern fn` makes a function available to the page:

[area](../../guide/area.vyrn)

`wasi-min.js` loads the module. It is a file without dependencies, in the directory [web](https://github.com/vyrn-lang/vyrn/blob/main/web/wasi-min.js) of the repository:

```js
import { runVyrn } from "./wasi-min.js";

const file = await fetch("area.wasm");
const { exports } = await runVyrn(await file.arrayBuffer());

exports.area(3, 4); // 12
exports.greeting("Ada"); // "Hello, Ada!"
```

`main` runs once while the module loads. Strings are converted in both directions.

## Call JavaScript from Vyrn {#import}

`extern fn` declares a function that the page provides:

[hour](../../guide/hour.vyrn)

```js
await runVyrn(bytes, {
    extern: { hourNow: () => new Date().getHours() },
    onStdout: (text) => console.log(text),
});
```

Outside a page there is no such function, and the call ends the program with an error.

| Vyrn | JavaScript |
| --- | --- |
| `Float64` `Float32` `Int32` and smaller | `number` |
| `Int64` `UInt64` | `BigInt` |
| `Bool` | `boolean` |
| `String` | `string` |
| `Array<UInt8>` | `Uint8Array` |

Other types are not allowed in such a function. For a record, pass [JSON](/guide/json.html).

## What works in a page {#limits}

| | In a page |
| --- | --- |
| `print` | goes to `onStdout` |
| `await sleep`, `fetch` | work |
| files | return an error |
| sockets, PostgreSQL, MySQL, Redis | are not available, and the module does not load |
| C libraries, Rust crates, SQLite | the module does not build |
| `std/parallel` | runs the jobs one after another |
