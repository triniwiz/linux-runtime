const { eq } = require('./harness.js');

const ws = new WebSocket(process.env.NS_TEST_WS);
ws.binaryType = 'arraybuffer';
const got = [];
ws.onopen = () => {
  eq(ws.readyState, WebSocket.OPEN, 'open');
  ws.send('hello');
  ws.send(new Uint8Array([1, 2, 3]));
};
ws.addEventListener('message', (e) => {
  got.push(typeof e.data === 'string' ? e.data : Array.from(new Uint8Array(e.data)));
  if (got.length === 2) ws.close(1000, 'done');
});
ws.onclose = (e) => got.push([e.code, e.wasClean]);

const refused = new WebSocket('ws://127.0.0.1:1/');
const events = [];
refused.onerror = () => events.push('error');
refused.onclose = (e) => events.push(e.code);

process.on('exit', () => {});
setTimeout(function check() {
  if (got.length < 3 || events.length < 2) return setTimeout(check, 10);
  eq(got, ['hello', [1, 2, 3], [1000, true]], 'echo and close');
  eq([ws.readyState, events], [WebSocket.CLOSED, ['error', 1006]], 'refused');
}, 10);
