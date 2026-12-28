fn main() {
    println!("cargo:rerun-if-changed=quickjs");
    cc::Build::new()
        .file("quickjs/quickjs-amalgam.c")
        .opt_level(2)
        .define("NDEBUG", None)
        .flag_if_supported("-ffunction-sections")
        .flag_if_supported("-fdata-sections")
        .flag_if_supported("/std:c11")
        .flag_if_supported("/experimental:c11atomics")
        .warnings(false)
        .compile("synxengine_quickjs");
}
