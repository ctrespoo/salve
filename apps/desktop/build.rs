fn main() {
    // O manifesto (DPI por monitor, asInvoker) já vem do gpui; aqui entra só o ícone.
    println!("cargo:rerun-if-changed=salve.rc");
    println!("cargo:rerun-if-changed=../../design/marca/salve.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_resource::compile("salve.rc", embed_resource::NONE)
            .manifest_optional()
            .expect("o ícone do executável precisa ser compilado");
    }
}
