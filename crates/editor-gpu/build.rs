// On Windows the device compiles its shaders with the workspace's own DXC (vendor/dxc/windows-x86_64, put there by
// scripts/fetch-dxc.sh): its path reaches the code as EDITOR_DXC_DLL, checked when the device is made.
use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
        let dll = manifest.join("../../vendor/dxc/windows-x86_64/dxcompiler.dll");
        println!("cargo:rerun-if-changed={}", dll.display());
        println!("cargo:rustc-env=EDITOR_DXC_DLL={}", dll.display());
    }
}
