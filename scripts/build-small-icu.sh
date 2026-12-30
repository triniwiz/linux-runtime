#!/bin/bash
# Writes icu/icudtl-small.dat: icu/icudtl.dat with English as its only language and no charset
# converters. The V8 runtimes link it in place of the full copy in rusty_v8.
# Needs Docker. Run it after changing icu/icudtl.dat.
set -euo pipefail
cd "$(dirname "$0")/.."

docker run --rm -i -v "$PWD/icu:/icu" ubuntu:24.04 bash -euo pipefail <<'S'
apt-get update -q >/dev/null
apt-get install -y -q --no-install-recommends icu-devtools >/dev/null
work=$(mktemp -d)
cd "$work"
# the names inside start with the file's
cp /icu/icudtl.dat icudt78l.dat
mkdir all small
# --ignore-deps: Chromium leaves out some locales that others are aliases of
icupkg --ignore-deps -x '*' -d all icudt78l.dat 2>/dev/null
icupkg --ignore-deps -l icudt78l.dat 2>/dev/null >items
awk -F/ '
    /\.cnv$|cnvalias|translit\// { next }
    # locales: de.res, zh_Hant.res, curr/de.res
    $NF != "res_index.res" && $NF ~ /^[a-z][a-z][a-z]?(_[A-Za-z0-9_]*)?\.res$/ && $NF !~ /^en(_[A-Z0-9_]+)?\.res$/ { next }
    # dictionaries and models for languages without spaces between words
    /dict$|_model|adaboost|jaml|_cj|cj_/ { next }
    { print }' items >list.txt
for index in $(grep 'res_index\.res$' list.txt); do
    folder=$(dirname "$index")
    # keeps English of the locales, which look like `de { "" }`
    derb -c "all/$index" | sed -E 's/^res_index/&:table(nofallback)/; s/Locales\{/Locales:table{/' |
        grep -vE '^//|^ +([a-df-z][a-z]|e[a-mo-z]|[a-z]{3})(_\w*)? \{ "" \}$' >index.txt
    genrb -q -d "all/$folder" index.txt
done
# Temporal needs the size of zoneinfo64.res, which ICU doesn't know for the last item
cp all/icuver.res all/zz.res
echo zz.res >>list.txt
icupkg --ignore-deps -a list.txt -s all new small/icudt78l.dat 2>/dev/null
cp small/icudt78l.dat /icu/icudtl-small.dat
S
ls -l icu/icudtl-small.dat
