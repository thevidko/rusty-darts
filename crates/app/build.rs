fn main() {
    slint_build::compile("ui/app.slint").expect("Slint build failed");
    #[cfg(windows)]
    windows_resources();
}

/// Embeds the icon and version information into `rusty-darts.exe`.
#[cfg(windows)]
fn windows_resources() {
    let icon = "../../packaging/windows/rusty-darts.ico";
    println!("cargo:rerun-if-changed={icon}");
    let mut res = winresource::WindowsResource::new();
    res.set_icon(icon)
        .set("ProductName", "Rusty Darts")
        .set("FileDescription", "Rusty Darts")
        .set(
            "LegalCopyright",
            "Code: MIT OR Apache-2.0. Name and artwork reserved; see LICENSE.md.",
        );
    if let Err(e) = res.compile() {
        panic!("cannot embed the Windows resources: {e}");
    }
}
