const { eq } = require('../harness');

eq(ARKUI_COLOR_STRATEGY_AVERAGE, 1, "enum member");
eq(ArkUI_ColorStrategy.ARKUI_COLOR_STRATEGY_AVERAGE, 1, "enum object");
eq(ArkUI_ColorStrategy.AVERAGE, 1, "short member name");
eq(ArkUI_ColorStrategy[1], "ARKUI_COLOR_STRATEGY_AVERAGE", "reverse mapping");
eq(typeof printf, "function", "lazy function global");
eq(Object.getOwnPropertyDescriptor(globalThis, "printf") !== undefined, true, "memoized");
eq(typeof Math.max, "function", "builtins still win");
