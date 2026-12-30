include!("../../../tests/conformance/runner.rs");

#[test]
fn conformance() {
    run_suite(env!("CARGO_BIN_EXE_ns-linux-v8"));
}

#[test]
fn icu_data_is_a_separate_package() {
    assert!(!has_icu_data(env!("CARGO_BIN_EXE_ns-linux-v8")));
}
