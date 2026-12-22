fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rerun-if-changed=assets/berth.ico");
        // GPUI loads icon ID 1. gpui-fast embeds the manifest, and two would not link.
        winresource::WindowsResource::new()
            .set_icon("assets/berth.ico")
            .compile()
            .expect("No se pudo incrustar el ícono de Berth");
    }
}
