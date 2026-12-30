// The export in `out/`: its directory, the one of its assets, and a server of it.
import { existsSync, readdirSync } from "node:fs";
import path from "node:path";
import { createServer } from "node:http";
import { readFile } from "node:fs/promises";
import { fileURLToPath } from "node:url";

export const OUT = fileURLToPath(new URL("../../out/", import.meta.url));
const versions = existsSync(OUT + "assets") ? readdirSync(OUT + "assets") : [];
if (versions.length !== 1) throw new Error(`out/assets has ${versions.length} versions, not one. Empty out/ and run: vyrn run site/export.vyrn out`);

// The address of the assets from the root of the site.
export const ASSETS = `assets/${versions[0]}/`;
export const asset = (name) => path.join(OUT, ASSETS, name);

export const TYPES = { ".html": "text/html", ".css": "text/css", ".js": "text/javascript", ".json": "application/json", ".wasm": "application/wasm", ".svg": "image/svg+xml", ".md": "text/markdown", ".xml": "application/rss+xml", ".txt": "text/plain", ".sh": "application/x-sh", ".ps1": "application/octet-stream" };

// Serves the export at `root`. `answer(name, body)` may answer another body for a file, or null for none.
export async function serveOut(answer = (name, body) => body) {
  const server = createServer(async (req, res) => {
    const name = decodeURIComponent(new URL(req.url, "http://x").pathname.slice(1));
    const body = answer(name, await readFile(path.join(OUT, name)).catch(() => null));
    res.writeHead(body ? 200 : 404, { "content-type": TYPES[path.extname(name)] ?? "application/octet-stream" }).end(body);
  });
  await new Promise((done) => server.listen(0, "127.0.0.1", done));
  return { server, root: `http://127.0.0.1:${server.address().port}/` };
}
