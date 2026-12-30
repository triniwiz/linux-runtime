include!("../../../tests/conformance/runner.rs");

#[test]
fn conformance() {
    run_suite(env!("CARGO_BIN_EXE_ns-linux-v8"));
}

#[test]
fn works_without_the_icu_package() {
    check_without_icu_package(env!("CARGO_BIN_EXE_ns-linux-v8"));
}
