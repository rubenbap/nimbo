//! Ícone e nome dos .exe. Só faz alguma coisa ao compilar para Windows.
fn main() {
    println!("cargo:rerun-if-changed=assets");
    if std::env::var("CARGO_CFG_WINDOWS").is_err() {
        return;
    }
    embed_resource::compile_for("assets/nimbo.rc", ["nimbo", "nimbo-guard"], embed_resource::NONE).manifest_optional().unwrap();
    embed_resource::compile_for("assets/ficheiros.rc", ["nimbo-files"], embed_resource::NONE).manifest_optional().unwrap();
}
