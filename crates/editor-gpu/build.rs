use std::path::PathBuf;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=EDITOR_DXC_DLL");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
        && std::env::var("PROFILE").as_deref() == Ok("debug")
    {
        let dll = match std::env::var("EDITOR_DXC_DLL") {
            Ok(path) if !path.is_empty() => PathBuf::from(path),
            _ => {
                let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR")?);
                let [own, outer] = ["../..", "../../.."].map(|up| {
                    manifest
                        .join(up)
                        .join("vendor/dxc/windows-x86_64/dxcompiler.dll")
                });
                if own.is_file() { own } else { outer }
            }
        };
        println!("cargo:rerun-if-changed={}", dll.display());
        println!("cargo:rustc-env=EDITOR_DEV_DXC_DLL={}", dll.display());
    }
    Ok(())
}
