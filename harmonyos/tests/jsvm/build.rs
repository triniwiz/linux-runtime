use std::path::PathBuf;

fn main() {
    let exports = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("exports.map");
    std::fs::write(&exports, "{ global: OH_JSVM_*; local: *; };\n").unwrap();
    cc::Build::new()
        .cpp(true)
        .cpp_link_stdlib(None)
        .include(std::env::var("DEP_NS_V8_NAPI_INCLUDE").unwrap())
        .include("../../../engines/v8/vendor/compat")
        .include("../../../engines/v8/vendor/compat-ohos")
        .include("../../../engines/v8/vendor/napi")
        .include("../../../engines/jsvm/csrc")
        .file("standin.cpp")
        .define("NAPI_VERSION", "8")
        .std("c++20")
        .opt_level(2)
        .warnings(false)
        .flag("-Wno-unguarded-availability-new")
        .link_lib_modifier("+whole-archive")
        .compile("jsvm_standin");
    println!("cargo:rustc-cdylib-link-arg=-Wl,--version-script={}", exports.display());
    println!("cargo:rustc-cdylib-link-arg=-Wl,-soname,libjsvm.so");
    println!("cargo:rustc-cdylib-link-arg=-lc++_static");
    println!("cargo:rustc-cdylib-link-arg=-lc++abi");
    println!("cargo:rustc-cdylib-link-arg=-Wl,--allow-multiple-definition");
    println!("cargo:rerun-if-changed=standin.cpp");
    println!("cargo:rerun-if-changed=../../../engines/jsvm/csrc/forward.h");
}
