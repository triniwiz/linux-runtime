import { AbilityConstant, Configuration, UIAbility, Want } from '@kit.AbilityKit';
import { fileIo } from '@kit.CoreFileKit';
import { i18n } from '@kit.LocalizationKit';
import { hilog } from '@kit.PerformanceAnalysisKit';
import { window } from '@kit.ArkUI';
import nativescript from 'libnativescript.so';

export default class EntryAbility extends UIAbility {
  onCreate(want: Want, launchParam: AbilityConstant.LaunchParam): void {
    const info = this.context.applicationInfo;
    const packaged = this.context.resourceDir;
    // files pushed while developing
    const synced = `${this.context.filesDir}/app`;
    const debug = info.debug;
    const host: Record<string, Object> = { 'ability': this, 'context': this.context };
    try {
      nativescript.start({
        app: debug && fileIo.accessSync(synced) ? synced : `${packaged}/app`,
        module: `${info.name}/${this.context.currentHapModuleInfo.name}`,
        metadata: `${packaged}/metadata.bin`,
        home: this.context.filesDir,
        locale: i18n.System.getSystemLocale(),
        timeZone: i18n.getTimeZone().getID(),
        cache: debug ? undefined : `${this.context.cacheDir}/code`,
        inspect: debug ? '9229' : undefined,
        host: host,
      });
    } catch (e) {
      hilog.error(0x4e53, 'NativeScript', '%{public}s', `${e}`);
    }
    nativescript.emit('launch', want, launchParam);
  }

  onNewWant(want: Want, launchParam: AbilityConstant.LaunchParam): void {
    // `ns run` after it pushed changed files
    if (this.context.applicationInfo.debug && want.parameters?.['nativescript'] === 'livesync') {
      nativescript.livesync();
      return;
    }
    nativescript.emit('newWant', want, launchParam);
  }

  onWindowStageCreate(stage: window.WindowStage): void {
    nativescript.expose('windowStage', stage);
    nativescript.emit('windowStageCreate', stage);
    stage.loadContent('pages/Index');
  }

  onWindowStageDestroy(): void {
    nativescript.emit('windowStageDestroy');
  }

  onForeground(): void {
    nativescript.emit('foreground');
  }

  onBackground(): void {
    nativescript.emit('background');
  }

  onConfigurationUpdate(config: Configuration): void {
    nativescript.emit('configuration', config);
  }

  onDestroy(): void {
    nativescript.emit('exit');
  }
}
