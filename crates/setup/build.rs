use embed_manifest::{embed_manifest, new_manifest};

/// The manifest asks for the current dialogs, and keeps Windows from asking for admin rights, which
/// it does for any program with "setup" in its name that does not say otherwise.
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    embed_resource::compile("../../assets/icon.rc", embed_resource::NONE).manifest_optional().expect("embed the icon");
    embed_manifest(new_manifest("synxengine-setup")).expect("embed the manifest");
}
