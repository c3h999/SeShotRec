fn main() {
    println!("cargo:rerun-if-changed=../../assets/SeShotRec.ico");
    println!("cargo:rerun-if-changed=../../assets/app.manifest");
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("../../assets/SeShotRec.ico");
        res.set_manifest_file("../../assets/app.manifest");
        res.set("ProductName", "SeShotRec");
        res.set("FileDescription", "SeShotRec — Screen Capture & Video Recorder");
        res.set("LegalCopyright", "Copyright (c) 2026 c3h999");
        res.compile().expect("Failed to compile Windows resources for seshotrec");
    }
}
