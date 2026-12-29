fn main() {
    let dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    println!("cargo:rerun-if-changed=exports.map");
    println!("cargo:rerun-if-changed=kits.json");
    // V8 addons get our `napi_*`, not the system's
    println!("cargo:rustc-cdylib-link-arg=-Wl,-Bsymbolic");
    println!("cargo:rustc-cdylib-link-arg=-Wl,-soname,libnativescript.so");
    println!("cargo:rustc-cdylib-link-arg=-Wl,--undefined-version,--version-script={dir}/exports.map");
    println!("cargo:rustc-cdylib-link-arg=-Wl,-z,defs");
    let has = |engine: &str| std::env::var_os(format!("CARGO_FEATURE_{engine}")).is_some();
    if !has("V8") {
        println!("cargo:rustc-cdylib-link-arg=-lc++_static");
        println!("cargo:rustc-cdylib-link-arg=-lc++abi");
    }
    if has("V8_NAPI") {
        // V8's own libc++ defines the exception classes too
        println!("cargo:rustc-cdylib-link-arg=-Wl,--allow-multiple-definition");
    }
}
