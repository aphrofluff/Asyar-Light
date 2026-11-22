fn main() {
    slint_build::compile_with_config(
        "ui/app.slint",
        slint_build::CompilerConfiguration::new().with_style("fluent".into()),
    )
    .expect("failed to compile ui/app.slint");

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        // Ordinal 1 is also what the tray icon loads (`Icon::from_resource(1, ..)`).
        res.set_icon("icons/icon.ico")
            .set("ProductName", "Asyar Light")
            .set("FileDescription", "Asyar Light")
            .set("CompanyName", "Asyar");
        res.compile()
            .expect("failed to embed the Windows icon resource");
    }
}
