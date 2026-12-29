import { util } from '@kit.ArkTS';
import { fileIo } from '@kit.CoreFileKit';
import { load } from 'ns:arkts';

onmessage = async ({ data }) => {
  try {
    const { greet, later, sum } = load('ets/Helper');
    class Names extends util.LRUCache {
      constructor() {
        super(4);
      }
      createDefault(key) {
        return `made ${key}`;
      }
    }
    // ArkTS timers and I/O need the thread's libuv loop
    const waited = await new Promise((resolve) => later(20, resolve));
    const text = await fileIo.readText(new URL(import.meta.url).pathname);
    postMessage({
      greeting: greet(data),
      made: new Names().get('one'),
      waited,
      read: text.length > 0,
      sum: await sum(2, 3),
    });
  } catch (e) {
    postMessage({ error: e.message });
  }
};
