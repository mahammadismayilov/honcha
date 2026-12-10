fn main() {
    // The default 1 MB Windows main-thread stack overflows in rune-kit's
    // Markdown inline-code rendering (deep span/pill resolution recursion;
    // upstream's own tests run on larger test-thread stacks and pass).
    // Reserve 64 MB for the main thread — virtual reservation, committed on
    // demand, so the cost is negligible.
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
            ["opencopper"],
            embed_resource::ParamsIncludeDirs([resources.clone()]),
        )
        .manifest_required()
        .expect("Could not embed the Windows app icon");
        let manifest = resources.join("opencopper.manifest");
        // Do this in the application, based on the target rather than the build host.
        println!("cargo:rustc-link-arg-bin=opencopper=/MANIFEST:EMBED,ID=1");
        println!(
            "cargo:rustc-link-arg-bin=opencopper=/MANIFESTINPUT:{}",
            manifest.display()
        );
    }
}
