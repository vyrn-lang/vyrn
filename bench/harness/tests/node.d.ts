// What the programs use of node, for `bun check` in tools.py. `@types/node` has the real types,
// and takes longer to read.
declare module "fs" {
  const fs: any;
  export = fs;
}
declare function require(name: "fs"): any;
declare const Buffer: any;
declare const process: any;
