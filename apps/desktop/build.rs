fn main() {
    // GPUI provides the manifest with per-monitor DPI and asInvoker. Add the icon here.
    println!("cargo:rerun-if-changed=salve.rc");
    println!("cargo:rerun-if-changed=../../design/brand/salve.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_resource::compile("salve.rc", embed_resource::NONE)
            .manifest_optional()
            .expect("Could not embed application icon");
    }
}
