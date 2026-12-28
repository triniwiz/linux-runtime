import { NodeContent } from '@kit.ArkUI';
import nativescript from 'libnativescript.so';

@Entry
@Component
struct Index {
  private content: NodeContent = new NodeContent();

  aboutToAppear(): void {
    nativescript.expose('uiContext', this.getUIContext());
    nativescript.expose('content', this.content);
    nativescript.emit('content', this.content);
  }

  onBackPress(): boolean {
    return nativescript.emit('back') === true;
  }

  build() {
    Stack() {
      ContentSlot(this.content)
    }
    .width('100%')
    .height('100%')
  }
}
