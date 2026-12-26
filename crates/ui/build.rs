//! Compile the AppKit popup bridge for the native macOS build.
fn main() {
    #[cfg(target_os = "macos")]
    {
        println!("cargo:rerun-if-changed=src/mac_popup.m");
        cc::Build::new()
            .file("src/mac_popup.m")
            .flag("-fobjc-arc")
            .compile("marke_popup");
        println!("cargo:rustc-link-lib=framework=AppKit");
    }
}
