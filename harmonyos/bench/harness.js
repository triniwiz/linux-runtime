// Times functions for scripts/bench.sh; run directly, prints a line per benchmark.
const median = (values) => values.sort((a, b) => a - b)[values.length >> 1];
const json = process.env.NS_BENCH_JSON === '1';
const filter = process.argv[2];
const results = {};

function report(name, value, unit, check) {
  results[name] = { value, check };
  if (!json) console.log(`${name.padEnd(34)} ${value.toFixed(value < 10 ? 2 : 1).padStart(9)} ${unit}`);
}

const loop = (id) =>
  new Function('fn', 'n', `const start = performance.now(); for (let i = 0; i < n; i++) fn(i); return performance.now() - start; // ${id}`);
const shared = loop('shared');
for (const fn of [() => 1, () => 2, () => 3, () => 4, () => 5]) shared(fn, 5000);

/**
 * Nanoseconds per call of `fn(i)`: median of 7 samples of about 8 ms. Each benchmark has its own loop,
 * so `fn` can be inlined into it; `inlined` false uses one that has seen too many functions for that.
 */
exports.call = function (name, fn, { inlined = true } = {}) {
  if (filter && !name.includes(filter)) return;
  const timed = inlined ? loop(name) : shared;
  const run = (n) => timed(fn, n);
  let n = 1000;
  for (let ms = run(n); ms < 8; ms = run(n)) n = Math.ceil(n * Math.min(10, 10 / Math.max(ms, 0.01)));
  const samples = [];
  for (let s = 0; s < 7; s++) samples.push((run(n) * 1e6) / n);
  report(name, median(samples), 'ns');
};

/** Milliseconds per run of `fn()`, warmed up first; its result must not depend on the engine. */
exports.work = function (name, fn) {
  if (filter && !name.includes(filter)) return;
  const samples = [];
  const check = String(fn());
  const begin = performance.now();
  while (performance.now() - begin < 60) fn();
  for (let s = 0; s < 5; s++) {
    const start = performance.now();
    fn();
    samples.push(performance.now() - start);
  }
  report(name, median(samples), 'ms', check);
};

exports.done = () => json && console.log(JSON.stringify(results));
