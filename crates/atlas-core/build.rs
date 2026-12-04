fn main() {
    // `option_env!` values are baked into the binary: rebuild when the release job changes them.
    println!("cargo:rerun-if-env-changed=ATLAS_UPDATE_REPO");
    println!("cargo:rerun-if-env-changed=ATLAS_UPDATE_PUBKEY");
    println!("cargo:rerun-if-changed=build.rs");
}
