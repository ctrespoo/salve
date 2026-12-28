fn main() {
    // GPUI provides the per-monitor DPI and asInvoker manifest.
    println!("cargo:rerun-if-changed=salve.rc");
    println!("cargo:rerun-if-changed=../../design/brand/salve.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let version = [
            concat!("SALVE_MAJOR=", env!("CARGO_PKG_VERSION_MAJOR")),
            concat!("SALVE_MINOR=", env!("CARGO_PKG_VERSION_MINOR")),
            concat!("SALVE_PATCH=", env!("CARGO_PKG_VERSION_PATCH")),
            concat!("SALVE_VERSION=\"", env!("CARGO_PKG_VERSION"), "\""),
        ];
        embed_resource::compile("salve.rc", version)
            .manifest_optional()
            .expect("Could not embed the Salve icon and version information");
    }
}
