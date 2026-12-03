fn main() {
    println!("cargo:rerun-if-env-changed=TENG_NO_UAC");
    let skip_uac = std::env::var("TENG_NO_UAC").as_deref() == Ok("1");

    let attrs = if skip_uac {
        tauri_build::Attributes::new()
    } else {
        let windows = tauri_build::WindowsAttributes::new().app_manifest(
            r#"
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <dependency>
    <dependentAssembly>
      <assemblyIdentity
        type="win32"
        name="Microsoft.Windows.Common-Controls"
        version="6.0.0.0"
        processorArchitecture="*"
        publicKeyToken="6595b64144ccf1df"
        language="*"
      />
    </dependentAssembly>
  </dependency>
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3">
    <security>
      <requestedPrivileges>
        <requestedExecutionLevel level="requireAdministrator" uiAccess="false" />
      </requestedPrivileges>
    </security>
  </trustInfo>
</assembly>
"#,
        );
        tauri_build::Attributes::new().windows_attributes(windows)
    };

    tauri_build::try_build(attrs).expect("failed to run tauri-build");
}
