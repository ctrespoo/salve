fn main() {
    println!("cargo:rerun-if-changed=../../design/brand/salve.ico");
    println!("cargo:rerun-if-changed=preview.rc");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_resource::compile("preview.rc", embed_resource::NONE)
            .manifest_optional()
            .expect("Preview icon");
    }
}
