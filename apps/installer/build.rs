fn main() {
    println!("cargo:rustc-link-arg=/STACK:67108864");

    let manifest_dir = std::path::PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap());
    let resources = manifest_dir.join("../../resources/windows");
    println!(
        "cargo:rerun-if-changed={}",
        resources.join("opencopper.manifest").display()
    );
    println!(
        "cargo:rerun-if-changed={}",
        resources.join("opencopper.rc").display()
    );
    println!(
        "cargo:rerun-if-changed={}",
        resources.join("opencopper.ico").display()
    );
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_resource::compile_for(
            "../../resources/windows/opencopper.rc",
            ["opencopper-setup"],
            embed_resource::ParamsIncludeDirs([resources.clone()]),
        )
        .manifest_required()
        .expect("Could not embed the Windows app icon");
        let manifest = resources.join("opencopper.manifest");
        println!("cargo:rustc-link-arg-bin=opencopper-setup=/MANIFEST:EMBED,ID=1");
        println!(
            "cargo:rustc-link-arg-bin=opencopper-setup=/MANIFESTINPUT:{}",
            manifest.display()
        );
    }
}
