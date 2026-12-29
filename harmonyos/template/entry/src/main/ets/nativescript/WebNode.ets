import { webview } from '@kit.ArkWeb';
import { BuilderNode, FrameNode, UIContext } from '@kit.ArkUI';

export interface WebEvents {
  attached: () => void;
  started: (url: string) => void;
  finished: (url: string) => void;
  failed: (error: string) => void;
}

class WebParams {
  controller: webview.WebviewController;
  events: WebEvents;
  zoom: boolean;

  constructor(controller: webview.WebviewController, events: WebEvents, zoom: boolean) {
    this.controller = controller;
    this.events = events;
    this.zoom = zoom;
  }
}

@Builder
function web(params: WebParams) {
  Web({ src: '', controller: params.controller })
    .zoomAccess(params.zoom)
    .fileAccess(true)
    .domStorageAccess(true)
    .onControllerAttached(() => params.events.attached())
    .onPageBegin((event) => params.events.started(event.url))
    .onPageEnd((event) => params.events.finished(event.url))
    .onErrorReceive((event) => {
      if (event.request.isMainFrame()) {
        params.events.failed(event.error.getErrorInfo());
      }
    })
    .width('100%')
    .height('100%')
}

export class WebNode {
  readonly controller: webview.WebviewController = new webview.WebviewController();
  private builder: BuilderNode<[WebParams]>;
  private events: WebEvents;

  constructor(context: UIContext, events: WebEvents) {
    this.events = events;
    this.builder = new BuilderNode(context);
    this.builder.build(wrapBuilder<[WebParams]>(web), new WebParams(this.controller, events, true));
  }

  get node(): FrameNode | null {
    return this.builder.getFrameNode();
  }

  setZoom(enabled: boolean): void {
    this.builder.update(new WebParams(this.controller, this.events, enabled));
  }

  dispose(): void {
    this.builder.dispose();
  }
}

export function createWebNode(context: UIContext, events: WebEvents): WebNode {
  return new WebNode(context, events);
}
