use std::path::PathBuf;

fn main() {
    let manifest_dir =
        PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let out_dir = PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR"));
    hobel_i18n::codegen::generate(&manifest_dir.join("i18n"), &out_dir)
        .expect("generate open-audible i18n catalog");
}
