#!/usr/bin/env python3
"""Writes module.modulemap, umbrella.h and clang-args.txt for the HarmonyOS SDK.

Each folder of headers is a module; the `@library` tags in its headers name the libraries
the runtime loads for it. Headers that aren't plain C are left out.

Usage: gen-sdk.py --sdk <sdk/default> [--arch aarch64|x86_64] --out DIR
"""

import argparse
import json
import os
import re
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor

HERE = os.path.dirname(os.path.abspath(__file__))

LIBC_HEADERS = """
aio.h alloca.h arpa/inet.h complex.h ctype.h dirent.h dlfcn.h err.h errno.h fcntl.h fenv.h fnmatch.h
ftw.h getopt.h glob.h grp.h iconv.h ifaddrs.h inttypes.h langinfo.h libgen.h link.h locale.h malloc.h
math.h net/if.h netdb.h netinet/in.h netinet/tcp.h poll.h pthread.h pwd.h regex.h sched.h search.h
semaphore.h setjmp.h signal.h spawn.h stddef.h stdint.h stdio.h stdlib.h string.h strings.h
sys/epoll.h sys/eventfd.h sys/file.h sys/inotify.h sys/ioctl.h sys/mman.h sys/param.h sys/prctl.h
sys/resource.h sys/select.h sys/sendfile.h sys/signalfd.h sys/socket.h sys/stat.h sys/statvfs.h
sys/syscall.h sys/sysinfo.h sys/time.h sys/timerfd.h sys/times.h sys/types.h sys/uio.h sys/un.h
sys/utsname.h sys/wait.h sys/xattr.h termios.h time.h ucontext.h uchar.h unistd.h utime.h
wchar.h wctype.h
""".split()

# libraries without `@library` tags
FIXED = {
    "EGL": ["libEGL.so"],
    "GLES3": ["libGLESv3.so"],
    "GLES2": ["libGLESv3.so"],
    "vulkan": ["libvulkan.so"],
    "SLES": ["libOpenSLES.so"],
    "unicode": ["libicu.so"],
    "zlib": ["libz.so"],
}

# the runtime's own Node-API and engine, kernel headers, and headers other modules pull in
SKIP = {
    "GL", "KHR", "TEEKit", "ark_runtime", "arpa", "asm-generic", "ddk", "drm", "fortify", "info", "linux",
    "misc", "mtd", "napi", "net", "netinet", "netpacket", "rdma", "scsi", "sound", "sys", "uv", "video",
    "vk_video", "xen",
}
# folders of several kits: each subfolder is a module
SPLIT = {"multimedia", "network", "database", "filemanagement", "AbilityKit", "ConnectivityKit"}


# headers that need another one first
AFTER = {
    "EGL/eglext.h": "EGL/egl.h",
    "GLES2/gl2ext.h": "GLES3/gl32.h",
    "vulkan/vulkan_ohos.h": "vulkan/vulkan.h",
}
PRELUDE = ["stdbool.h", "stddef.h", "stdint.h", "uchar.h"]

REFERENCE = re.compile(r"(?<=[\w>])\s*&\s*(?=\w+\s*[,)])")
UNTAGGED = re.compile(r"must use 'struct' tag to refer to type '(\w+)'")


def patched(text):
    """C++ references as the pointers they are in the ABI; preprocessor lines stay."""
    lines = text.split("\n")
    return "\n".join(l if l.lstrip().startswith("#") else REFERENCE.sub(" *", l) for l in lines)


def module_of(relative):
    parts = relative.split("/")
    depth = 2 if parts[0] in SPLIT and len(parts) > 2 else 1
    return "/".join(parts[:depth])


def headers_of(include):
    for folder, dirs, files in os.walk(include):
        relative = os.path.relpath(folder, include)
        if relative == ".":
            dirs[:] = [d for d in dirs if d not in SKIP and not d.startswith("asm-") and not d.endswith("-linux-ohos")]
            continue
        for f in sorted(files):
            if f.endswith(".h"):
                yield os.path.join(relative, f)


def libraries(path):
    with open(path, encoding="utf-8", errors="replace") as f:
        return re.findall(r"@library\s+(lib[\w.\-]+\.so)", f.read())


def write_overlay(path, headers):
    folder = os.path.join(os.path.dirname(path), "patched")
    os.makedirs(folder, exist_ok=True)
    entries = []
    for i, header in enumerate(headers):
        with open(header, encoding="utf-8", errors="replace") as f:
            text = f.read()
        fixed = patched(text)
        if fixed == text:
            continue
        copy = os.path.join(folder, f"{i}.h")
        with open(copy, "w") as f:
            f.write(fixed)
        entries.append({"name": header, "type": "file", "external-contents": copy})
    with open(path, "w") as f:
        json.dump({"version": 0, "use-external-names": False, "roots": entries}, f, indent=1)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--sdk", required=True)
    ap.add_argument("--arch", default="aarch64")
    ap.add_argument("--out", required=True)
    args = ap.parse_args()

    native = os.path.join(args.sdk, "openharmony/native")
    triple = f"{args.arch}-linux-ohos"
    include = os.path.join(native, "sysroot/usr/include")
    includes = [i for i in (include, os.path.join(args.sdk, "hms/native/sysroot/usr/include")) if os.path.isdir(i)]
    os.makedirs(args.out, exist_ok=True)
    overlay = os.path.join(args.out, "overlay.yaml")
    flags = [
        f"--target={triple}", "-ivfsoverlay", overlay, "-DVK_USE_PLATFORM_OHOS",
        f"-isystem{include}/{triple}", *(f"-isystem{i}" for i in includes), f"-isystem{HERE}/include",
    ]
    clang = os.path.join(native, "llvm/bin/clang")

    def prelude(structs):
        return [f"#include <{h}>" for h in PRELUDE] + [f"typedef struct {n} {n};" for n in structs]

    def compiles(header):
        """Whether it compiles, and the structs it uses without their tag."""
        structs, before = [], [f"#include <{AFTER[header]}>"] if header in AFTER else []
        while True:
            source = "\n".join(prelude(structs) + before + [f"#include <{header}>", ""])
            p = subprocess.run(
                [clang, *flags, "-fsyntax-only", "-ferror-limit=0", "-x", "c", "-w", "-"],
                input=source, capture_output=True, text=True,
            )
            missing = [n for n in dict.fromkeys(UNTAGGED.findall(p.stderr)) if n not in structs]
            if p.returncode == 0 or not missing:
                return header, p.returncode == 0, structs
            structs += missing

    modules = {"libc": {"dirs": [include], "headers": LIBC_HEADERS, "links": ["libc.so"]}}
    modules["zlib"] = {"dirs": [], "files": ["zlib.h", "zconf.h"], "headers": ["zlib.h"], "links": FIXED["zlib"]}
    found = [(i, h) for i in includes for h in headers_of(i)]
    write_overlay(overlay, [os.path.join(i, h) for i, h in found])
    with ThreadPoolExecutor(os.cpu_count()) as pool:
        compiled = list(pool.map(compiles, [h for _, h in found]))
    results = {h: ok for h, ok, _ in compiled}
    structs = sorted({n for _, ok, names in compiled if ok for n in names})
    for root, header in found:
        path = module_of(header)
        m = modules.setdefault(path, {"dirs": [], "headers": [], "links": list(FIXED.get(path, []))})
        folder = os.path.join(root, path)
        if folder not in m["dirs"]:
            m["dirs"].append(folder)
        if not results[header]:
            continue
        m["headers"].append(header)
        m["links"] += [l for l in libraries(os.path.join(root, header)) if l not in m["links"]]
    skipped = sorted(h for h, ok in results.items() if not ok)
    modules = {n: m for n, m in modules.items() if m["headers"]}

    with open(os.path.join(args.out, "module.modulemap"), "w") as f:
        for path, m in modules.items():
            f.write(f"module {path.split('/')[-1]} [system] {{\n")
            for i, d in enumerate(m["dirs"]):
                f.write(f'  module dir{i} {{ umbrella "{d}" }}\n')
            for i, h in enumerate(m.get("files", [])):
                f.write(f'  module file{i} {{ header "{include}/{h}" }}\n')
            for l in m["links"]:
                f.write(f'  link "{l}"\n')
            f.write("}\n\n")
    with open(os.path.join(args.out, "umbrella.h"), "w") as f:
        f.write("\n".join(prelude(structs)) + "\n")
        for path, m in modules.items():
            f.write(f"// {path}\n")
            headers = sorted(m["headers"], key=lambda h: h in AFTER)
            f.writelines(f"#include <{h}>\n" for h in headers)
    with open(os.path.join(args.out, "clang-args.txt"), "w") as f:
        f.write("\n".join(flags) + "\n")

    for path, m in modules.items():
        if not m["links"]:
            print(f"warning: {path}: no library", file=sys.stderr)
    print(f"{len(modules)} modules, {sum(len(m['headers']) for m in modules.values())} headers")
    if skipped:
        print(f"skipped {len(skipped)} headers that aren't plain C: {' '.join(skipped)}")


if __name__ == "__main__":
    main()
