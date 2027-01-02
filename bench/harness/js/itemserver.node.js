// A transcription of bench/harness/vyrn/itemserver.vyrn. The port is the first argument.
const { createServer } = require("http");

createServer((req, res) => {
  const id = req.url.startsWith("/items/") ? parseInt(req.url.slice(7), 10) : NaN;
  if (Number.isNaN(id)) {
    res.writeHead(404, { "content-type": "text/plain" });
    res.end("not found");
    return;
  }
  const body = JSON.stringify({ id, name: `Item ${id}`, cents: (id * 31) % 10007, tags: ["new", "blue"] });
  res.writeHead(200, { "content-type": "application/json", "content-length": Buffer.byteLength(body) });
  res.end(body);
}).listen(Number(process.argv[2]), "127.0.0.1");
