fn main() {
    println!("cargo:rerun-if-changed=resources/windows/opencopper.manifest");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let manifest = std::path::PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap())
            .join("resources/windows/opencopper.manifest");
        // Do this in the application, based on the target rather than the build host.
        // GPUI's Windows build script does not run when cross-compiling from Linux.
        println!("cargo:rustc-link-arg-bin=opencopper=/MANIFEST:EMBED,ID=1");
        println!("cargo:rustc-link-arg-bin=opencopper-graphics-check=/MANIFEST:EMBED,ID=1");
        println!(
            "cargo:rustc-link-arg-bin=opencopper=/MANIFESTINPUT:{}",
            manifest.display()
        );
        println!(
            "cargo:rustc-link-arg-bin=opencopper-graphics-check=/MANIFESTINPUT:{}",
            manifest.display()
        );
    }
}
