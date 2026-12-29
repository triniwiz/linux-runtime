#!/usr/bin/env python3
"""Writes harmonyos/nativescript/kits.json: `{kit: {symbol: [module, export]}}` from the SDK."""
import glob, json, os, re, sys

sdk = sys.argv[1] if len(sys.argv) > 1 else "/Applications/DevEco-Studio.app/Contents/sdk/default"
# declarations only, with nothing to load
TYPES = {"@ohos.base", "@ohos.annotation"}
kits = {}
for path in sorted(glob.glob(f"{sdk}/*/ets/build-tools/ets-loader/kit_configs/@kit.*.json")):
    kit = kits.setdefault(os.path.basename(path)[: -len(".json")], {})
    for symbol, entry in json.load(open(path))["symbols"].items():
        source = re.sub(r"\.d\.e?ts$", "", entry["source"])
        if source not in TYPES:
            kit[symbol] = [source, entry["bindings"]]

out = os.path.join(os.path.dirname(__file__), "../nativescript/kits.json")
json.dump(kits, open(out, "w"), separators=(",", ":"), sort_keys=True)
print(f"{len(kits)} kits, {sum(map(len, kits.values()))} symbols")
