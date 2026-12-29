fn main() {
    // napi_* must stay in the binary for addons: link the shim whole
    cc::Build::new()
        .cpp(true)
        .cpp_link_stdlib(None)
        .include("../v8/vendor/napi")
        .include("csrc")
        .file("csrc/jsvm-api.cpp")
        .define("NAPI_VERSION", "8")
        .std("c++17")
        .opt_level(2)
        .flag("-Wno-unguarded-availability-new")
        .link_lib_modifier("+whole-archive")
        .compile("jsvm_napi");
    println!("cargo:rustc-link-lib=jsvm");
    println!("cargo:rustc-link-arg-bins=-rdynamic");
    println!("cargo:rustc-link-arg=-lc++_static");
    println!("cargo:rustc-link-arg=-lc++abi");
    println!("cargo:rerun-if-changed=csrc");
}
