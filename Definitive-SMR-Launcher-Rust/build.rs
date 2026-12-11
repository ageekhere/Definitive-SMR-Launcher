fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    winresource::WindowsResource::new()
        .set_icon("assets/icon.ico")
        .set("LegalCopyright", "Copyright ageekhere")
        .compile()
        .expect("compile launcher icon");
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("gnu") {
        println!("cargo:rerun-if-changed=assets/runtime/WebView2Loader.dll");
        let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
        let profile = out
            .ancestors()
            .find(|p| p.file_name().is_some_and(|n| n == "build"))
            .and_then(|p| p.parent())
            .expect("Cargo profile directory");
        std::fs::copy(
            "assets/runtime/WebView2Loader.dll",
            profile.join("WebView2Loader.dll"),
        )
        .expect("stage Windows WebView2 loader");
    }
}
