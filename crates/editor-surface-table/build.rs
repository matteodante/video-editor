fn main() {
    napi_build::setup();
    if std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "macos") {
        println!("cargo:rustc-cdylib-link-arg=-Wl,-dead_strip");
        println!("cargo:rustc-cdylib-link-arg=-Wl,-S");
        println!("cargo:rustc-cdylib-link-arg=-Wl,-x");
    }
}
