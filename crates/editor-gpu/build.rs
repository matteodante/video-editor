use std::path::PathBuf;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
        && std::env::var("PROFILE").as_deref() == Ok("debug")
    {
        let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR")?);
        let dll = manifest.join("../../../vendor/dxc/windows-x86_64/dxcompiler.dll");
        println!("cargo:rerun-if-changed={}", dll.display());
        println!("cargo:rustc-env=EDITOR_DXC_DLL={}", dll.display());
    }
    Ok(())
}
