# HarmonyOS's libc is musl too. Adds what the system has and Alpine doesn't:
# its additions to libc and libicu.so, ICU's C API without version suffixes.
FROM node:22-alpine
RUN apk add --no-cache build-base icu-dev icu-data-full jemalloc
COPY libc.c /tmp/
RUN set -e; cd /tmp; case $(uname -m) in x86_64) jump=jmp ;; *) jump=b ;; esac; \
    nm -D --defined-only /usr/lib/libicuuc.so /usr/lib/libicui18n.so | awk '$2 == "T" { print $3 }' | \
      sed -nE 's/^(u[a-z0-9]*_[A-Za-z0-9_]*)_[0-9]+$/.globl \1\n.type \1,%function\n\1: '$jump' &/p' > icu.s; \
    gcc -shared -o /usr/lib/libicu.so icu.s -licui18n -licuuc; \
    gcc -O2 -shared -fPIC -o /usr/lib/libohos_libc.so libc.c
