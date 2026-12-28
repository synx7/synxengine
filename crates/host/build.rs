use embed_manifest::{embed_manifest, manifest::DpiAwareness, new_manifest};

/// The manifest gives real pixel sizes on scaled monitors. It also declares Windows 8+ support,
/// without which Windows ignores WS_EX_LAYERED on child windows and the wallpaper stays invisible.
fn main() {
    embed_resource::compile("../../assets/icon.rc", embed_resource::NONE).manifest_optional().expect("embed the icon");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../../assets/library.bin");
    embed_manifest(new_manifest("synxengine").dpi_awareness(DpiAwareness::PerMonitorV2)).expect("embed the manifest");
}
