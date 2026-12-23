fn main() {
    #[cfg(windows)]
    {
        println!("cargo:rerun-if-changed=assets/icons/icon.ico");
        let mut res = winresource::WindowsResource::new();
        // Auto-discover Windows SDK rc.exe if not already on PATH
        let sdk_bin = std::path::Path::new(r"C:\Program Files (x86)\Windows Kits\10\bin");
        if sdk_bin.exists() {
            if let Ok(entries) = std::fs::read_dir(sdk_bin) {
                let mut dirs: Vec<_> = entries
                    .flatten()
                    .map(|e| e.path().join("x64"))
                    .filter(|p| p.join("rc.exe").exists())
                    .collect();
                dirs.sort();
                if let Some(latest) = dirs.last() {
                    res.set_toolkit_path(&latest.to_string_lossy());
                }
            }
        }
        res.set_icon("assets/icons/icon.ico");
        res.set("ProductName", "clipon. for Windows");
        res.set(
            "FileDescription",
            "clipon. — Local-first Pure-Rust Encrypted Clipboard Manager",
        );
        res.set("LegalCopyright", "Copyright (c) yunlongz (MIT License)");
        res.set_manifest(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0" xmlns:asmv3="urn:schemas-microsoft-com:asm.v3">
  <assemblyIdentity version="2.0.1.0" processorArchitecture="*" name="com.lansolo.clipon.win" type="win32"/>
  <description>clipon. for Windows</description>
  <dependency>
    <dependentAssembly>
      <assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0" processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/>
    </dependentAssembly>
  </dependency>
  <asmv3:application>
    <asmv3:windowsSettings>
      <dpiAware xmlns="http://schemas.microsoft.com/SMI/2005/WindowsSettings">true/pm</dpiAware>
      <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2, PerMonitor</dpiAwareness>
    </asmv3:windowsSettings>
  </asmv3:application>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application>
      <supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/>
    </application>
  </compatibility>
</assembly>
"#,
        );
        if let Err(err) = res.compile() {
            println!("cargo:warning=winresource compile skipped: {err}");
        }
    }
}
