use std::path::Path;

fn main() {
    println!("cargo:rustc-check-cfg=cfg(has_embedded_payload)");
    println!("cargo:rustc-check-cfg=cfg(has_embedded_ffmpeg)");
    println!("cargo:rerun-if-changed=../../assets/SeShotRec.ico");
    println!("cargo:rerun-if-changed=../../assets/app.manifest");
    println!("cargo:rerun-if-changed=payload/SeShotRec.exe.zst");
    println!("cargo:rerun-if-changed=payload/ffmpeg.exe.zst");

    if Path::new("payload/SeShotRec.exe.zst").is_file() {
        println!("cargo:rustc-cfg=has_embedded_payload");
    }
    if Path::new("payload/ffmpeg.exe.zst").is_file() {
        println!("cargo:rustc-cfg=has_embedded_ffmpeg");
    }

    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("../../assets/SeShotRec.ico");
        res.set_manifest_file("../../assets/app.manifest");
        res.set("ProductName", "SeShotRec Setup");
        res.set("FileDescription", "SeShotRec Installer");
        res.set("LegalCopyright", "Copyright (c) 2026 c3h999");
        res.compile().expect("Failed to compile Windows resources for seshotrec-setup");
    }
}
