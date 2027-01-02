// The query cache stands in for the transport of both clients of std/web/rpc:
// `rpcClient` calls `vyrnRpcCall(proc, body)`, `client` `vyrnRpcCall(proc, path, body)`.
//
// Run: node --test web/test/
import { test } from "node:test";
import assert from "node:assert/strict";
import { createQueryClient } from "../vyrn-query.js";

test("each form of a call asks its own address with its own body", async () => {
  const asked = [];
  const said = [];
  const qc = createQueryClient({
    staleTime: 60_000,
    fetchImpl: async (url, { body }) => {
      asked.push([url, body]);
      return new Response(`for ${body}`);
    },
  });
  qc.bind({
    vyrnRpcDoneUsersById: (id, status, body) => said.push([Number(id), body]),
    vyrnRpcDoneGetUser: (id, status, body) => said.push([Number(id), body]),
  });
  qc.vyrnRpcCall("usersById", "/_/users/byId", '{"id":7}');
  qc.vyrnRpcCall("usersById", "/_/users/byId", '{"id":8}');
  qc.vyrnRpcCall("usersById", "/_/users/byId", '{"id":7}');
  qc.vyrnRpcCall("getUser", '{"id":7}');
  await new Promise((done) => setTimeout(done, 20));
  assert.deepEqual(asked, [
    ["/_/users/byId", '{"id":7}'],
    ["/_/users/byId", '{"id":8}'],
    ["/rpc/getUser", '{"id":7}'],
  ]);
  assert.deepEqual(said.sort((a, b) => a[0] - b[0]), [
    [1, 'for {"id":7}'],
    [2, 'for {"id":8}'],
    [3, 'for {"id":7}'],
    [4, 'for {"id":7}'],
  ]);
});
