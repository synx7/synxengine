fn main() {
    println!("cargo:rerun-if-changed=quickjs");
    println!("cargo:rerun-if-changed=src/shim.c");
    cc::Build::new()
        .files(["quickjs/quickjs-amalgam.c", "src/shim.c"])
        .opt_level(2)
        .define("NDEBUG", None)
        .flag_if_supported("-ffunction-sections")
        .flag_if_supported("-fdata-sections")
        .flag_if_supported("/std:c11")
        .flag_if_supported("/experimental:c11atomics")
        .warnings(false)
        .compile("asciiwall_quickjs");
}
