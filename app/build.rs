// Embeds the icon and version information into Windows executables.
fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/icon.ico")
            .set("ProductName", "TetherKVM")
            .set("FileDescription", "TetherKVM - USB KVM client")
            .set("CompanyName", "TetherKVM contributors")
            .set("LegalCopyright", "GPL-3.0-or-later");
        if let Err(e) = res.compile() {
            // Missing resource compiler must not break development builds.
            println!("cargo:warning=could not embed Windows resources: {e}");
        }
    }
}
