// What a page's own procedure call gives for each answer a server may send. The client is
// generated, built and called through vyrn-rpc.js.
// Run: node --test web/test/, with a release `vyrn`.
import { test } from "node:test";
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdir, mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { runVyrnRpc } from "../vyrn-rpc.js";

const exe = process.platform === "win32" ? "vyrn.exe" : "vyrn";
const vyrn = fileURLToPath(new URL(`../../compiler/target/release/${exe}`, import.meta.url));

const API = `import { Failing, FailureStatus } from "std/http"
export type LendError = "no such book" | "already lent"
impl Failing for LendError {
    fn status(self) -> FailureStatus {
        return match self {
            "no such book" => 404,
            "already lent" => 422,
        }
    }
}
export type Lent = Result<Bool, LendError>
export type Req = { export n: Int64 }
export fn lend(r: Req) -> Lent {
    return Ok(true)
}
`;

const PAGE = `import { client } from "std/web/rpc"
import { booksLend, vyrnRpcDoneBooksLend, RpcReply, Done, Rejected, Failed, Lent, Req } from client("./api")

extern fn tell(text: String)

fn said(reply: RpcReply<Lent>) {
    tell(match reply {
        Done(lent) => match lent {
            Ok(yes) => "ok \\{yes}",
            Err(why) => "error \\{why}",
        },
        Rejected(issues) => "rejected \\{issues[0].path}",
        Failed(why) => "failed \\{why}",
    })
}

export extern fn ask(n: Int64) {
    booksLend(Req { n: n }, said)
}

fn main() -> Int64 {
    return 0
}
`;

test("an `Err` reaches the caller with any status, and a broken answer does not", async () => {
  const dir = await mkdtemp(join(tmpdir(), "vyrn-rpc-"));
  try {
    await mkdir(join(dir, "api"));
    await writeFile(join(dir, "api", "books.vyrn"), API);
    await writeFile(join(dir, "page.vyrn"), PAGE);
    execFileSync(vyrn, ["build", "page.vyrn", "-o", "page.wasm", "--target", "wasm"], { cwd: dir });
    const answers = [
      [200, '{"Ok":true}', "ok true"],
      [404, '{"Err":"no such book"}', "error no such book"],
      [422, '{"Err":"already lent"}', "error already lent"],
      [422, '{"issues":[{"path":"n","rule":"json.type","values":{}}]}', "rejected n"],
      [404, '{"Err":"another word"}', "failed procedure `booksLend` failed with status 404"],
      [502, "bad gateway", "failed procedure `booksLend` failed with status 502"],
    ];
    let out = "";
    const fetchImpl = async (url, { body }) => {
      assert.equal(url, "/_/books/lend");
      const [status, text] = answers[JSON.parse(body).n];
      return new Response(text, { status });
    };
    const { exports } = await runVyrnRpc(await readFile(join(dir, "page.wasm")), {
      fetchImpl,
      extern: { tell: (text) => (out = text) },
    });
    for (const [n, [, , want]] of answers.entries()) {
      out = "";
      exports.ask(BigInt(n));
      await new Promise((done) => setTimeout(done, 20));
      assert.equal(out, want);
    }
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
});
