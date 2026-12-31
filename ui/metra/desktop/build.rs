use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    let target = std::env::var("TARGET").unwrap_or_default();
    if target.contains("windows-msvc") {
        println!("cargo:rustc-link-arg-bin=metra=/STACK:16777216");
        // GPUI 0.3 / gpui-fast already embeds the Win32 manifest (PerMonitorV2 + Common-Controls v6)
        // in gpui.lib; only embed the icon resource here.
        let embed_manifest = false;
        if embed_manifest {
            println!("cargo:rustc-link-arg-bin=metra=/MANIFEST:NO");
        }
        embed_windows_resources(embed_manifest);
    }
}

const WINDOWS_MANIFEST: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <assemblyIdentity version="1.0.0.0" processorArchitecture="*" name="Metra" type="win32"/>
  <dependency>
    <dependentAssembly>
      <assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0" processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/>
    </dependentAssembly>
  </dependency>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application>
      <supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/>
    </application>
  </compatibility>
  <application xmlns="urn:schemas-microsoft-com:asm.v3">
    <windowsSettings>
      <dpiAware xmlns="http://schemas.microsoft.com/SMI/2005/WindowsSettings">true/pm</dpiAware>
      <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness>
      <longPathAware xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">true</longPathAware>
      <activeCodePage xmlns="http://schemas.microsoft.com/SMI/2019/WindowsSettings">UTF-8</activeCodePage>
    </windowsSettings>
  </application>
</assembly>
"#;

fn embed_windows_resources(embed_manifest: bool) {
    let manifest_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap_or_default());
    let default_ico = manifest_dir.join("../../../assets/metra-icono-pro2/metra.ico");
    println!("cargo:rerun-if-changed={}", default_ico.display());
    let Ok(ico) = default_ico.canonicalize() else {
        println!("cargo:warning=No se encontró el ícono por defecto: {}", default_ico.display());
        return;
    };
    let Some(rc_exe) = find_rc_exe() else {
        println!("cargo:warning=No se encontró rc.exe para embeber el ícono de Windows en metra.exe");
        return;
    };
    let out_dir = PathBuf::from(std::env::var("OUT_DIR").unwrap_or_default());
    let rc_path = out_dir.join("metra_icon.rc");
    let res_path = out_dir.join("metra_icon.res");
    // Strip the Windows verbatim prefix (`\\?\`) which rc.exe does not accept.
    let clean = |p: &Path| {
        let s = p.to_string_lossy();
        s.strip_prefix(r"\\?\").unwrap_or(&s).replace('\\', "\\\\")
    };
    let mut rc_content = format!("1 ICON \"{}\"\n", clean(&ico));
    if embed_manifest {
        let manifest_path = out_dir.join("metra.manifest");
        if std::fs::write(&manifest_path, WINDOWS_MANIFEST).is_err() {
            return;
        }
        rc_content.push_str(&format!("1 24 \"{}\"\n", clean(&manifest_path)));
    }
    if std::fs::write(&rc_path, rc_content).is_err() {
        return;
    }
    let ok = Command::new(rc_exe)
        .args(["/nologo", "/fo"])
        .arg(&res_path)
        .arg(&rc_path)
        .status()
        .is_ok_and(|s| s.success());
    if ok {
        println!("cargo:rustc-link-arg-bin=metra={}", res_path.display());
    }
}

fn find_rc_exe() -> Option<PathBuf> {
    if Command::new("rc.exe").arg("/?").output().is_ok() {
        return Some(PathBuf::from("rc.exe"));
    }
    let kits = Path::new(r"C:\Program Files (x86)\Windows Kits\10\bin");
    let mut versions: Vec<PathBuf> = std::fs::read_dir(kits)
        .ok()?
        .filter_map(|e| e.ok().map(|e| e.path().join("x64").join("rc.exe")))
        .filter(|p| p.is_file())
        .collect();
    versions.sort();
    versions.pop()
}
