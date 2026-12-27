fn main() {
    println!("cargo:rerun-if-changed=app.rc");
    println!("cargo:rerun-if-changed=app.manifest");
    println!("cargo:rerun-if-changed=icons");
    embed_resource::compile("app.rc", embed_resource::NONE).manifest_required().unwrap();
    // Optional graphics DLLs, absent on some WinPE and Server Core images: loaded on first use so the other tools still start.
    // mfplay.dll is not linked at all: player.rs looks up MFPCreateMediaPlayer when the player opens.
    // /DELAYLOAD is an MSVC linker flag: the GNU toolchain has no delayimp, so there the DLLs are ordinary imports.
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        for dll in ["d2d1", "dwrite"] {
            println!("cargo:rustc-link-arg=/DELAYLOAD:{dll}.dll");
        }
        println!("cargo:rustc-link-arg=delayimp.lib");
    }
}
