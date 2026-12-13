//! Embeds the app's icon in the Windows executable; other platforms have nothing to embed.

fn main() {
    println!("cargo:rerun-if-changed=assets/code-code.rc");
    println!("cargo:rerun-if-changed=assets/code-code.ico");
    embed_resource::compile("assets/code-code.rc", embed_resource::NONE)
        .manifest_required()
        .unwrap();
}
