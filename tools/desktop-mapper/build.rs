//! Builds the icon into the Windows program. Other targets need nothing here: the window sets its
//! own icon, and the Mac app bundle carries `assets/icon.icns`.

fn main() {
    println!("cargo::rerun-if-changed=assets/icon.rc");
    println!("cargo::rerun-if-changed=assets/icon.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_resource::compile("assets/icon.rc", embed_resource::NONE).manifest_optional().unwrap();
    }
}
