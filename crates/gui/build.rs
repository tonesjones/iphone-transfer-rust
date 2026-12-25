fn main() {
    println!("cargo:rerun-if-changed=icons/photoxfer.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        winresource::WindowsResource::new()
            .set_icon("icons/photoxfer.ico")
            // Task Manager and the taskbar menu show these.
            .set("FileDescription", "PhotoKeep")
            .set("ProductName", "PhotoKeep")
            .compile()
            .expect("embed the app icon");
    }
}
