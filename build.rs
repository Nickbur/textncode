/// Explorer, Task Manager and the file's Properties read these; the version
/// comes from Cargo.toml.
fn main() {
    #[cfg(windows)]
    if std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|system| system == "windows") {
        let mut details = winresource::WindowsResource::new();
        details.set_icon("assets/icon.ico");
        details.set("ProductName", "textncode");
        details.set("FileDescription", "textncode");
        details.set("CompanyName", "burakov");
        details.set("LegalCopyright", "Copyright (c) 2026 Mykola Burakov");
        details.set("OriginalFilename", "textncode.exe");
        details.set("InternalName", "textncode");
        details.compile().expect("the icon goes into the program");
    }
    println!("cargo:rerun-if-changed=assets/icon.ico");
}
