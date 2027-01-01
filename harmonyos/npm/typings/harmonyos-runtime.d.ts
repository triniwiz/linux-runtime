/**
 * Additions of the NativeScript HarmonyOS runtime to the shared `interop` API, and its modules.
 * C declarations come from the c!*.d.ts files, generated from the runtime's metadata.
 */
declare module interop {
	/**
	 * A Pointer to the same memory that calls `free` (default: libc `free`) with it once it's
	 * collected. Keep the returned Pointer, not `ptr`.
	 */
	function adopt(ptr: Pointer, free?: Function): Pointer;

	/** Zero-copy view of native memory. `free` runs when the buffer is collected. */
	function bufferFromData(data: Pointer, length: number, free?: Function): ArrayBuffer;

	/** C function pointer that calls `func`, cached until `release(func)`. */
	function callback(func: Function, signature: { returns: Type<any>; args: Type<any>[] }): Pointer & FunctionReference<any>;

	/** NUL-terminated copy of `value`, garbage collected with the returned Pointer. */
	function cstring(value: string): Pointer;

	/** Frees the C function pointers made for `func`; returns how many were freed. */
	function release(func: Function): number;

	/** The C types this runtime adds to `interop.types`. */
	interface PlatformTypes {
		/** `void *`. */
		readonly pointer: Type<Pointer | null>;
		readonly long: Type<number>;
		readonly longdouble: Type<number>;
		/** A NUL-terminated `char *`. */
		readonly UTF8CString: Type<string | null>;
	}
}

declare module 'ns:interop' {
	interface Pointer {
		/** Whether `other` is the same address. */
		equals(other: Pointer | number | bigint): boolean;
	}
}

declare namespace nativescript {
	/** Keeps the event loop alive, e.g. while waiting on callbacks from other threads. */
	function ref(): void;
	function unref(): void;
}

declare module 'ns:arkts' {
	/** What the app's ArkTS exposed. Empty in workers. */
	interface Host {
		/** The UIAbility. */
		ability: any;
		/** The ability's UIAbilityContext. */
		context: any;
		/** window.WindowStage, from `windowStageCreate`. */
		windowStage: any;
		/** The page's UIContext, from `content`. */
		uiContext: any;
		/** The page's NodeContent, from `content`. */
		content: any;
		[name: string]: any;
	}

	const host: Host;

	interface Events {
		launch: (want: any, launchParam: any) => void;
		newWant: (want: any, launchParam: any) => void;
		windowStageCreate: (stage: any) => void;
		windowStageDestroy: () => void;
		/** The page is there to add nodes to. */
		content: (content: any) => void;
		foreground: () => void;
		background: () => void;
		/** Return true to handle it. */
		back: () => boolean | void;
		configuration: (config: any) => void;
		exit: () => void;
	}

	/** Listens to an event of the ability. An event waits for its first listener. */
	function on<K extends keyof Events>(event: K, listener: Events[K]): void;
	function on(event: string, listener: (...args: any[]) => any): void;
	function off(event: string, listener: Function): void;

	/** Loads an ArkTS module: a system one, a package, or a file of the app like `ets/Some`. */
	function load(name: string): any;

	/** Lets a JavaScript instance of an ArkTS class that ArkTS was given be collected. */
	function release(object: object): void;

	/** Calls `f` with the napi_env and napi_value pointers of `value`. */
	function withHandle<T>(value: any, f: (env: interop.Pointer, value: interop.Pointer) => T): T;

	/** The ArkUI_NodeContentHandle of an ArkTS NodeContent, by default the page's. */
	function nodeContent(content?: any): interop.Pointer;
}

declare module '@kit.*';
declare module '@ohos.*';
declare module '@hms.*';
declare module '@system.*';
declare module '@arkts.*';
