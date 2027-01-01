//! Compiles napi-android's V8 shim (v8-api.cpp) and csrc/v8_jsr.cpp against
//! the v8 crate's headers; rusty_v8's static lib provides the V8 symbols.
use std::path::PathBuf;

/// The v8 crate's C++ headers, from its registry source (`DEP_V8_*` isn't exported). The
/// version comes from the Cargo.lock that resolved it, so the headers match the linked lib.
fn v8_include() -> PathBuf {
    let (lock, version) = locked_v8_version();
    println!("cargo:rerun-if-changed={}", lock.display());
    let home = std::env::var_os("CARGO_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var("HOME").unwrap()).join(".cargo"));
    let src = home.join("registry/src");
    std::fs::read_dir(&src)
        .into_iter()
        .flatten()
        .flatten()
        .map(|index| index.path().join(format!("v8-{version}/v8/include")))
        .find(|include| include.join("v8.h").exists())
        .unwrap_or_else(|| panic!("v8-{version}/v8/include not found under {src:?}"))
}

/// The v8 version in the nearest Cargo.lock above this crate, and that lock's path.
fn locked_v8_version() -> (PathBuf, String) {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let lock = manifest
        .ancestors()
        .map(|dir| dir.join("Cargo.lock"))
        .find(|lock| lock.exists())
        .expect("no Cargo.lock above the crate");
    let text = std::fs::read_to_string(&lock).unwrap();
    let mut lines = text.lines();
    while let Some(line) = lines.next() {
        if line == r#"name = "v8""# {
            let version = lines.next().and_then(|l| l.strip_prefix(r#"version = ""#)?.strip_suffix('"'));
            if let Some(version) = version {
                return (lock, version.to_owned());
            }
        }
    }
    panic!("no v8 package in {lock:?}");
}

fn main() {
    let vendor = PathBuf::from("vendor");
    let ohos = std::env::var("CARGO_CFG_TARGET_ENV").unwrap() == "ohos";
    // 32-bit ARM builds use V8's own libc++, from a V8 built from source
    let arm32 = std::env::var("CARGO_CFG_TARGET_ARCH").unwrap() == "arm";
    let mut build = cc::Build::new();
    if arm32 {
        build.cpp_link_stdlib(None);
    } else if ohos {
        build.cpp_link_stdlib(None).include(vendor.join("compat-ohos"));
    } else {
        // libstdc++ (clang here would pick a GCC without its C++ headers)
        build.compiler("g++");
    }
    // napi_* must stay in the binary for addons: link the shim whole
    build
        .cpp(true)
        .include(v8_include())
        .include(vendor.join("shim"))
        .include(vendor.join("napi"))
        .include(vendor.join("compat"))
        .files(["shim/v8-api.cpp", "shim/SimpleAllocator.cpp"].map(|f| vendor.join(f)))
        .file("csrc/v8_jsr.cpp")
        .define("NAPI_VERSION", "8")
        // V8 > 13 code paths (SetAccessorProperty, ...)
        .define("__V8_13__", None)
        .std("c++20")
        .opt_level(2)
        .warnings(false)
        .link_lib_modifier("+whole-archive")
        .compile("v8_napi");
    println!("cargo:rustc-link-arg-bins=-rdynamic");
    if ohos {
        println!("cargo:rustc-link-arg=-lc++_static");
        println!("cargo:rustc-link-arg=-lc++abi");
        // V8's own libc++ defines the exception classes too
        println!("cargo:rustc-link-arg=-Wl,--allow-multiple-definition");
    } else if !arm32 {
        println!("cargo:rustc-link-lib=stdc++");
    }
    println!("cargo:include={}", v8_include().display());
    println!("cargo:rerun-if-changed=vendor");
    println!("cargo:rerun-if-changed=csrc");
}
