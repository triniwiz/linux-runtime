import { dep } from '../http-fixtures/dep.mjs';
// strict mode: the global has to exist
onmessage = null;
const inner = new Worker(new URL('./echo.js', import.meta.url));
inner.onmessage = (e) => { inner.terminate(); postMessage([typeof dep, e.data.echo.n]); close(); };
inner.postMessage({ n: 5 });
