fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rerun-if-changed=assets/berth.ico");
        // gpui-pre-windows loads IMAGE_ICON with resource ID 1.
        winresource::WindowsResource::new()
            .set_icon("assets/berth.ico")
            .compile()
            .expect("No se pudo incrustar el ícono de Berth");
    }
}
