const { eq } = require('./harness.js');
const base = process.env.NS_TEST_HTTP;

// a promise that never settles would end the script early
const timeout = setTimeout(() => { throw new Error('timed out'); }, 20000);

(async () => {
  const r = await fetch(base + '/json');
  eq([r.ok, r.status, r.headers.get('X-Test'), await r.json()], [true, 200, 'yes', { hello: 'world' }], 'GET json');

  const post = await fetch(base + '/echo', { method: 'POST', headers: { 'x-echo': 'hi' }, body: 'payload é' });
  eq(await post.text(), 'POST hi payload é', 'POST');

  const bytes = await fetch(base + '/echo', { method: 'PUT', body: new Uint8Array([97, 98]).subarray(1) });
  eq(await bytes.text(), 'PUT  b', 'binary body');

  const missing = await fetch(base + '/nope');
  eq([missing.ok, missing.status, await missing.text()], [false, 404, ''], '404');

  const redirected = await fetch(base + '/redirect');
  eq([redirected.redirected, redirected.url.endsWith('/json')], [true, true], 'redirect');
  eq((await fetch(base + '/redirect', { redirect: 'manual' })).status, 302, 'manual redirect');

  const file = await fetch(new URL('http-fixtures/dep.mjs', 'file://' + __dirname + '/'));
  eq((await file.arrayBuffer()).byteLength > 0, true, 'file URL');

  const controller = new AbortController();
  const aborted = fetch(base + '/json', { signal: controller.signal }).catch((e) => e.name);
  controller.abort();
  eq(await aborted, 'AbortError', 'abort');

  const failed = await fetch('http://127.0.0.1:1/').catch((e) => e);
  eq([failed instanceof TypeError, failed.message.startsWith('fetch failed: ')], [true, true], 'network error');
  clearTimeout(timeout);
})();
