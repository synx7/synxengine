use embed_manifest::{embed_manifest, new_manifest};
use std::{env, fs, path::PathBuf};

const FEED: &str = "https://github.com/synx7/synxengine/releases";
const KEY: &str = "../../assets/release-public.blob";

/// The manifest asks for the current dialogs, and keeps Windows from asking for admin rights, which
/// it does for any program with "setup" in its name that does not say otherwise.
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    embed_resource::compile("../../assets/icon.rc", embed_resource::NONE).manifest_optional().expect("embed the icon");
    embed_manifest(new_manifest("synxengine-setup")).expect("embed the manifest");

    // `tools/test-update.ps1` builds an updater that trusts another server and another key.
    // `tools/release.ps1` refuses to run while this is set.
    println!("cargo:rerun-if-env-changed=SYNXENGINE_TEST");
    let (feed, key) = match env::var_os("SYNXENGINE_TEST").map(PathBuf::from) {
        Some(test) => (fs::read_to_string(test.join("feed.txt")).expect("feed.txt"), test.join("key.blob")),
        None => (FEED.into(), KEY.into()),
    };
    println!("cargo:rerun-if-changed={}", key.display());
    println!("cargo:rustc-env=SYNXENGINE_FEED={}", feed.trim());
    fs::copy(key, PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("key.blob")).expect("copy the public key");
}
