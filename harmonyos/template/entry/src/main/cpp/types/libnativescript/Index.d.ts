export interface StartOptions {
  /** Folder of the app's JavaScript. */
  app: string;
  /** `bundle/module`, to load ArkTS files of the app from JavaScript. */
  module: string;
  /** Defaults to `metadata.bin` in `app`. */
  metadata?: string;
  /** Working directory. */
  home?: string;
  /** The device's, for `Date` and `Intl`. */
  locale?: string;
  timeZone?: string;
  /** Where V8 keeps the bytecode of the app's scripts between launches. */
  cache?: string;
  /** Port for Chrome DevTools. */
  inspect?: string;
  /** Values for `host` of `ns:arkts`, there before the app runs. */
  host?: object;
}

declare const nativescript: {
  start(options: StartOptions): void;
  /** Runs the `ns:arkts` listeners of `event`. Without any, the event waits for the first. */
  emit(event: string, ...args: Object[]): Object | undefined;
  /** Sets `host[name]` of `ns:arkts`. */
  expose(name: string, value: Object): void;
  /** Applies changed app files. */
  livesync(): void;
};
export default nativescript;
