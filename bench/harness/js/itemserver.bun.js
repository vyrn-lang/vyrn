// A transcription of bench/harness/vyrn/itemserver.vyrn. The port is the first argument.
Bun.serve({
  port: Number(process.argv[2]),
  hostname: "127.0.0.1",
  fetch(req) {
    const path = new URL(req.url).pathname;
    const id = path.startsWith("/items/") ? parseInt(path.slice(7), 10) : NaN;
    if (Number.isNaN(id)) return new Response("not found", { status: 404 });
    return Response.json({ id, name: `Item ${id}`, cents: (id * 31) % 10007, tags: ["new", "blue"] });
  },
});
