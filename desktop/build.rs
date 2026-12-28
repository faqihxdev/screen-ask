fn main() {
    println!("cargo:rerun-if-changed=icons/light.ico");
    // Explorer shows the lowest icon number as the app's own, so this follows Tauri's 32512.
    let windows =
        tauri_build::WindowsAttributes::new().append_rc_content(r#"32513 ICON "icons/light.ico""#);
    let attributes = tauri_build::Attributes::new().windows_attributes(windows);
    tauri_build::try_build(attributes).expect("build script");
}
