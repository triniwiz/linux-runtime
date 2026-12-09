// node:module, starting with the prelude @nativescript/vite emits
import { createRequire as __nsCreateRequire } from "node:module";const require = __nsCreateRequire("app:///");
import { eq } from './harness.js';
import nodeModule, { createRequire } from 'node:module';

eq(require('./esm-fixtures/plain.cjs').kind, 'commonjs', 'createRequire("app:///") resolves from the app folder');
eq(typeof createRequire === 'function' && createRequire === __nsCreateRequire, true, 'named export');
eq(nodeModule.createRequire === createRequire, true, 'default export');
eq((await import('node:module')).createRequire === createRequire, true, 'import()');

const fromFile = createRequire(import.meta.url);
eq(fromFile('./esm-fixtures/plain.cjs').dir.endsWith('/esm-fixtures'), true, 'createRequire(file URL) resolves from its folder');
const fromDir = createRequire(new URL('./esm-fixtures/', import.meta.url));
eq(fromDir('./plain.cjs').kind, 'commonjs', 'createRequire(folder URL/) resolves inside it');
eq(require('./esm-fixtures/plain.cjs') === fromFile('./esm-fixtures/plain.cjs'), true, 'one module cache');

let missing;
try { await import('node:fs'); } catch (e) { missing = e.message; }
eq(missing, 'No such built-in module: node:fs', 'other node: modules stay unavailable');
