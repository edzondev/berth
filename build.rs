fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rerun-if-changed=assets/berth.ico");
        // GPUI loads icon ID 1. gpui-fast leaves the Common Controls manifest to the host.
        winresource::WindowsResource::new()
            .set_icon("assets/berth.ico")
            .set_manifest(
                r#"<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <dependency>
    <dependentAssembly>
      <assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls"
        version="6.0.0.0" processorArchitecture="*" publicKeyToken="6595b64144ccf1df"/>
    </dependentAssembly>
  </dependency>
</assembly>"#,
            )
            .compile()
            .expect("No se pudo incrustar el ícono de Berth");
    }
}
