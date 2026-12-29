import { on, nodeContent } from 'ns:arkts';
import { deviceInfo } from '@kit.BasicServicesKit';
import { promptAction } from '@kit.ArkUI';

const pointer = OH_ArkUI_QueryModuleInterfaceByName(ArkUI_NativeAPIVariantKind.ARKUI_NATIVE_NODE, 'ArkUI_NativeNodeAPI_1');
const ui = new interop.Reference(ArkUI_NativeNodeAPI_1, pointer).value;

function set(node, attribute, { numbers, string }) {
  const item = new ArkUI_AttributeItem();
  if (numbers) {
    item.value = interop.handleof(numbers);
    item.size = numbers.length;
  }
  if (string !== undefined) item.string = string;
  ui.setAttribute(node, attribute, item);
}
const text = (node, value) => set(node, NODE_TEXT_CONTENT, { string: value });

on('content', () => {
  const column = ui.createNode(ARKUI_NODE_COLUMN);
  set(column, NODE_WIDTH_PERCENT, { numbers: new Float32Array([1]) });
  set(column, NODE_PADDING, { numbers: new Float32Array([96, 24, 24, 24]) });

  const title = ui.createNode(ARKUI_NODE_TEXT);
  text(title, `NativeScript on ${deviceInfo.marketName} (${deviceInfo.osFullName})`);
  set(title, NODE_FONT_SIZE, { numbers: new Float32Array([22]) });

  const button = ui.createNode(ARKUI_NODE_BUTTON);
  let taps = 0;
  set(button, NODE_BUTTON_LABEL, { string: 'Tap me' });
  ui.registerNodeEvent(button, NODE_ON_CLICK, 1, null);
  ui.registerNodeEventReceiver((event) => {
    if (OH_ArkUI_NodeEvent_GetTargetId(event) !== 1) return;
    text(title, `${++taps} taps`);
    promptAction.showToast({ message: `Hello from NativeScript ${process.versions.nativescript}` });
  });

  ui.addChild(column, title);
  ui.addChild(column, button);
  OH_ArkUI_NodeContent_AddNode(nodeContent(), column);
});
