fn main() {
    println!("cargo:rerun-if-changed=assets/app.manifest");
    println!("cargo:rerun-if-changed=assets/app.rc");
    println!("cargo:rerun-if-changed=assets/presets.json");
    println!("cargo:rerun-if-changed=assets/catalog.json");

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    match std::env::var("CARGO_CFG_TARGET_ENV").as_deref() {
        Ok("msvc") => {
            let manifest = std::path::Path::new("assets/app.manifest")
                .canonicalize()
                .expect("assets/app.manifest must exist");
            println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
            println!(
                "cargo:rustc-link-arg-bins=/MANIFESTINPUT:{}",
                manifest.display()
            );
        }
        Ok("gnu") => {
            let out_dir = std::env::var("OUT_DIR").expect("OUT_DIR");
            let res_path = std::path::Path::new(&out_dir).join("dashx_manifest.o");
            for tool in ["llvm-windres", "x86_64-w64-mingw32-windres", "windres"] {
                if let Ok(status) = std::process::Command::new(tool)
                    .args(["assets/app.rc", "-O", "coff", "-o"])
                    .arg(&res_path)
                    .status()
                    && status.success()
                {
                    println!("cargo:rustc-link-arg-bins={}", res_path.display());
                    break;
                }
            }
        }
        _ => {}
    }
}
