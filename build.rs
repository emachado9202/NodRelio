fn main() {
    println!("cargo:rerun-if-changed=assets/NodRelio.ico");
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        winresource::WindowsResource::new()
            .set("ProductName", "NodRelio")
            .set("FileDescription", "NodRelio")
            .set_icon("assets/NodRelio.ico")
            .compile()
            .expect("Could not embed the Windows icon");
    }
}
