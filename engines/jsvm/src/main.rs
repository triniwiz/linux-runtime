fn main() -> std::process::ExitCode {
    nativescript_napi_buffer::keep();
    nativescript_napi::cli::main_with_flags("jsvm", nativescript_jsvm::init)
}
