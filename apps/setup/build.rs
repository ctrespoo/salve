fn main() {
    println!("cargo:rerun-if-changed=setup.rc");
    println!("cargo:rerun-if-changed=setup.manifest");
    println!("cargo:rerun-if-changed=../../design/brand/salve.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let version = [
            concat!("SALVE_MAJOR=", env!("CARGO_PKG_VERSION_MAJOR")),
            concat!("SALVE_MINOR=", env!("CARGO_PKG_VERSION_MINOR")),
            concat!("SALVE_PATCH=", env!("CARGO_PKG_VERSION_PATCH")),
            concat!("SALVE_VERSION=\"", env!("CARGO_PKG_VERSION"), "\""),
        ];
        embed_resource::compile("setup.rc", version)
            .manifest_required()
            .expect("Could not embed the installer icon, manifest and version information");
        // Load system libraries only from System32. The installer usually runs from the downloads folder,
        // where any other file could have been saved.
        println!("cargo:rustc-link-arg-bins=/DEPENDENTLOADFLAG:0x800");
    }
}
