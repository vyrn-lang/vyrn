// A transcription of examples/allcores.vyrn: a worker per core, each taking the
// next row that none has. N is the first argument.
const { Worker, isMainThread, workerData, parentPort } = require("worker_threads");
const os = require("os");

function stepsAt(x, y) {
  let a = 0;
  let b = 0;
  for (let step = 0; step < 500; step++) {
    const aa = a * a;
    const bb = b * b;
    if (aa + bb > 4) return step;
    b = 2 * a * b + y;
    a = aa - bb + x;
  }
  return 500;
}

function rows(size, next) {
  let sum = 0;
  for (let y; (y = Atomics.add(next, 0, 1)) < size; ) {
    for (let x = 0; x < size; x++) sum += stepsAt((3 * x) / size - 2, (2 * y) / size - 1);
  }
  return sum;
}

if (isMainThread) {
  const size = Number(process.argv[2] || 100);
  const next = new Int32Array(new SharedArrayBuffer(4));
  const answers = [];
  // The main thread is one of the workers.
  for (let i = 1; i < os.availableParallelism(); i++) {
    answers.push(new Promise((done, fail) => {
      const worker = new Worker(__filename, { workerData: { size, next } });
      worker.on("message", done);
      worker.on("error", fail);
    }));
  }
  setImmediate(() => {
    const own = rows(size, next);
    Promise.all(answers).then((sums) => console.log(`steps ${sums.reduce((a, b) => a + b, own)}`));
  });
} else {
  parentPort.postMessage(rows(workerData.size, workerData.next));
}
