// Runs the bridge's tests with the real ArkTS engine.
import nativescript from 'libnativescript.so';
import sample from './sample.js';

export function start(options: Record<string, Object>): void {
  const all: any = sample;
  all.gc = () => { for (let i = 0; i < 200; i++) new Array(20000).fill({}); };
  all.done = (failures: number) => nativescript.emit('done', failures);
  options.host = { early: { on: true }, sample: all };
  nativescript.start(options);
  nativescript.emit('early', 'kept');
  nativescript.expose('context', { filesDir: '/data', where() { return this.filesDir; } });
  nativescript.emit('ready');
}
