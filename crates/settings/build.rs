fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    embed_resource::compile("../../assets/icon.rc", embed_resource::NONE).manifest_optional().expect("embed the icon");
}
