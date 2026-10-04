fn main() {
    println!("cargo:rerun-if-changed=resources/windows/opencopper.manifest");
    println!("cargo:rerun-if-changed=resources/windows/opencopper.rc");
    println!("cargo:rerun-if-changed=resources/windows/opencopper.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_resource::compile_for(
            "resources/windows/opencopper.rc",
            ["opencopper", "opencopper-graphics-check"],
            embed_resource::ParamsIncludeDirs([std::path::PathBuf::from(
                std::env::var_os("CARGO_MANIFEST_DIR").unwrap(),
            )
            .join("resources/windows")]),
        )
        .manifest_required()
        .expect("Could not embed the Windows app icon");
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
