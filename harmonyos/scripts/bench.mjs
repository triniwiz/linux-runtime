// Runs in the container, see bench.sh.
import { spawnSync } from 'node:child_process';
import { statSync } from 'node:fs';

const rounds = Number(process.env.ROUNDS);
const metadata = 'target/metadata/aarch64/metadata.bin';
const targets = [
  ['V8', 'ns-linux', { NS_JITLESS: '0' }],
  ['V8 jitless', 'ns-linux', { NS_JITLESS: '1' }],
  ['V8 napi', 'ns-linux-v8', { NS_JITLESS: '0' }],
  ['V8 napi jitless', 'ns-linux-v8', { NS_JITLESS: '1' }],
  ['Hermes', 'ns-linux-hermes', {}],
  ['QuickJS', 'ns-linux-quickjs', {}],
];
const median = (values) => values.sort((a, b) => a - b)[values.length >> 1];
const run = (command, args, env) => {
  const child = spawnSync(command, args, { env: { ...process.env, ...env }, encoding: 'utf8' });
  if (child.status !== 0) throw new Error(`${command} ${args.join(' ')}: ${child.stderr}`);
  return child;
};

const tables = { js: {}, ffi: {}, process: {} };
const checks = {};
const add = (table, name, target, value) => ((tables[table][name] ??= {})[target] ??= []).push(value);
for (let round = 0; round < rounds; round++) {
  // rotated, so no engine always runs first
  for (let i = 0; i < targets.length; i++) {
    const [target, binary, env] = targets[(i + round) % targets.length];
    const path = `target/bench/${binary}`;
    for (const script of ['js', 'ffi']) {
      const out = run(path, ['--metadata', metadata, `harmonyos/bench/${script}.js`], { ...env, NS_BENCH_JSON: '1' }).stdout;
      for (const [name, { value, check }] of Object.entries(JSON.parse(out))) {
        add(script, name, target, value);
        if ((checks[name] ??= check) !== check) throw new Error(`${target}: ${name} gave ${check}, not ${checks[name]}`);
      }
    }
    for (let s = 0; s < 7; s++) {
      const start = performance.now();
      run(path, ['--metadata', metadata, '-e', '0'], env);
      add('process', 'startup, empty script (ms)', target, performance.now() - start);
    }
    const time = run('time', ['-f', '%M', path, '--metadata', metadata, '-e', '0'], env);
    add('process', 'peak memory, empty script (MB)', target, Number(time.stderr.trim().split('\n').pop()) / 1024);
    add('process', 'stripped binary (MB)', target, statSync(path).size / 2 ** 20);
  }
}

for (const rows of Object.values(tables)) {
  for (const row of Object.values(rows)) for (const target in row) row[target] = { median: median(row[target]), min: row[target][0], max: row[target].at(-1) };
}
if (process.env.JSON) {
  console.log(JSON.stringify(tables, null, 1));
} else {
  const format = (v) => v.toFixed(v < 10 ? 2 : v < 100 ? 1 : 0);
  for (const [title, rows] of [['Plain JS, ms', tables.js], ['Interop, ns per call', tables.ffi], ['Process', tables.process]]) {
    console.log(`\n| ${title} | ${targets.map((t) => t[0]).join(' | ')} |\n|---|${'---:|'.repeat(targets.length)}`);
    for (const [name, row] of Object.entries(rows)) console.log(`| ${name} | ${targets.map((t) => format(row[t[0]].median)).join(' | ')} |`);
  }
}
