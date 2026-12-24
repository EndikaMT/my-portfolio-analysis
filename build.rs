//! Build script.
//!
//! When targeting Windows, embeds the `assets/icon.ico` icon and the version
//! information (`assets/my-portfolio-analysis.rc`) into the `.exe`.
//! On Linux and macOS it does nothing.

fn main() {
    println!("cargo:rerun-if-changed=assets/my-portfolio-analysis.rc");
    println!("cargo:rerun-if-changed=assets/icon.ico");
    println!("cargo:rerun-if-env-changed=MPA_NO_ICON");

    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os == "windows" && std::env::var_os("MPA_NO_ICON").is_none() {
        embed_resource::compile("assets/my-portfolio-analysis.rc", embed_resource::NONE)
            .manifest_optional()
            .expect("could not compile the Windows resource (icon)");
    }
}
