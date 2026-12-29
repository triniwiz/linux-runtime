// Runs the template's app the way EntryAbility and Index do.
const modules = {
  '@ohos.deviceInfo': { marketName: 'Test Phone', osFullName: 'HarmonyOS' },
  '@ohos.promptAction': { showToast: ({ message }) => console.log('toast', message.replace(/ [\d.]+$/, '')) },
};
global.loadArkTS = (name) => modules[name];
const native = { exports: {} };
process.dlopen(native, process.argv[2]);
native.exports.start({ app: `${__dirname}/../../template/entry/src/main/resources/resfile/app`, module: 'a/entry', metadata: process.argv[3] });
const content = { constructor: 'NodeContent' };
native.exports.expose('content', content);
native.exports.emit('content', content);
setTimeout(() => process.exit(0), 50);
