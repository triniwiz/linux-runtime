globalThis.__tlaStallRuns = (globalThis.__tlaStallRuns || 0) + 1;
await new Promise(() => {});
