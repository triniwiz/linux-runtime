// Plain JavaScript: ns-linux harmonyos/bench/js.js [filter]
const { work, done } = require('./harness.js');

const fib = (n) => (n < 2 ? n : fib(n - 1) + fib(n - 2));
work('recursion (fib 23)', () => fib(23));

work('integer loop', () => {
  let x = 1;
  for (let i = 0; i < 400_000; i++) x = (Math.imul(x, 31) + i) | 0;
  return x;
});

work('float math (n-body)', () => {
  const p = [0, 1, 0, 5, 0, 1, -4, 1, 0.5].map((v, i) => ({ x: v, y: i, vx: 0, vy: 0, m: 1 + i }));
  for (let step = 0; step < 300; step++) {
    for (const a of p) {
      for (const b of p) {
        if (a === b) continue;
        const dx = b.x - a.x, dy = b.y - a.y;
        const f = (b.m * 0.001) / Math.pow(dx * dx + dy * dy + 0.01, 1.5);
        a.vx += dx * f;
        a.vy += dy * f;
      }
    }
    for (const a of p) { a.x += a.vx * 0.01; a.y += a.vy * 0.01; }
  }
  return p.reduce((s, a) => s + a.x, 0).toFixed(6);
});

class Node { constructor(v, next) { this.v = v; this.next = next; } get() { return this.v; } }
work('objects and method calls', () => {
  let head = null, sum = 0;
  for (let i = 0; i < 40_000; i++) head = new Node(i, head);
  for (let n = head; n; n = n.next) sum += n.get();
  return sum;
});

work('array map/filter/sort', () => {
  const a = Array.from({ length: 10_000 }, (_, i) => (i * 7919) % 10_007);
  return a.map((x) => x * 2).filter((x) => x % 3).sort((x, y) => x - y).reduce((s, x, i) => (s + x * i) % 1e9, 0);
});

work('Map and Set', () => {
  const m = new Map(), s = new Set();
  for (let i = 0; i < 15_000; i++) { m.set('k' + (i % 5000), i); s.add(i % 7000); }
  let t = 0;
  for (const [k, v] of m) t += v + k.length;
  return t + s.size;
});

work('string building', () => {
  let s = '';
  for (let i = 0; i < 20_000; i++) s += String.fromCharCode(97 + (i % 26)) + i;
  return s.split('a').join('b').length;
});

const doc = JSON.stringify(Array.from({ length: 800 }, (_, i) => ({ id: i, name: 'item ' + i, tags: ['a', 'b'], price: i / 4 })));
work('JSON parse + stringify', () => JSON.stringify(JSON.parse(doc)).length);

const text = 'The year 2024-05-17 and user@example.com, then 1999-12-31. '.repeat(200);
work('regular expressions', () =>
  text.replace(/(\d{4})-(\d\d)-(\d\d)/g, '$3/$2/$1').length + text.match(/[\w.]+@[\w.]+\w/g).length);

work('typed array', () => {
  const a = new Float64Array(20_000);
  for (let pass = 0; pass < 5; pass++) for (let i = 0; i < a.length; i++) a[i] = a[i] * 0.5 + i;
  return a[19_999];
});

done();
