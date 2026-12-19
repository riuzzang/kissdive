//! Puts the kiss mark into the Windows program as its icon. `assets/icon.ico` is drawn by
//! `kissdive icon assets`.

fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    println!("cargo:rerun-if-changed=build.rs");
    #[cfg(windows)]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut resource = winresource::WindowsResource::new();
        resource.set_icon("assets/icon.ico");
        // Without the icon the program still works, so a missing resource compiler only warns.
        if let Err(e) = resource.compile() {
            println!("cargo:warning=the program was built without its icon: {e}");
        }
    }
}
