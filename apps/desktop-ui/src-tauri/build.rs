use std::path::PathBuf;

const APP_MANIFEST: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <assemblyIdentity
    version="0.1.0.0"
    processorArchitecture="*"
    name="io.tunakvm.desktop"
    type="win32"
  />
  <description>TunaKVM Desktop UI</description>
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
        <requestedExecutionLevel level="asInvoker" uiAccess="false"/>
      </requestedPrivileges>
    </security>
  </trustInfo>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application>
      <supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/>
      <supportedOS Id="{1f676c76-80e1-4239-95bb-83d0f6d0da78}"/>
    </application>
  </compatibility>
  <application xmlns="urn:schemas-microsoft-com:asm.v3">
    <windowsSettings>
      <dpiAware xmlns="http://schemas.microsoft.com/SMI/2005/WindowsSettings">true/pm</dpiAware>
      <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2, PerMonitor</dpiAwareness>
    </windowsSettings>
  </application>
</assembly>
"#;

fn emit_msvc_manifest() {
    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let target_env = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if target_os == "windows" && target_env == "msvc" {
        let out_dir = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR missing"));
        let manifest_path = out_dir.join("app.manifest");
        // The preview desktop entry prompts via Windows UAC. Helpers inherit
        // the interactive user's token and never request UIAccess.
        let manifest = if cfg!(feature = "admin-preview") {
            APP_MANIFEST.replace("level=\"asInvoker\"", "level=\"requireAdministrator\"")
        } else {
            APP_MANIFEST.to_owned()
        };
        std::fs::write(&manifest_path, manifest).expect("failed to write app.manifest");
        println!("cargo:rustc-link-arg-bins=/MANIFESTUAC:NO");
        println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
        println!("cargo:rustc-link-arg-bins=/MANIFESTINPUT:{}", manifest_path.display());
    }
}

fn run_tauri_build_without_manifest() {
    let attrs = tauri_build::Attributes::new()
        .windows_attributes(tauri_build::WindowsAttributes::new_without_app_manifest());
    tauri_build::try_build(attrs).expect("failed to run tauri-build");
}

fn main() {
    // Always embed Common-Controls v6 manifest via MSVC linker (avoids RC.EXE dependency
    // and prevents duplicate RT_MANIFEST conflicts with tauri-winres).
    emit_msvc_manifest();

    #[cfg(windows)]
    {
        if std::env::var("LANKVM_SKIP_WINRES").as_deref() == Ok("1") {
            let res = std::panic::catch_unwind(|| {
                run_tauri_build_without_manifest();
            });
            if res.is_err() {
                println!(
                    "cargo:warning=Skipped Windows .rc icon compilation (LANKVM_SKIP_WINRES=1); Common-Controls v6 manifest is still embedded via /MANIFEST:EMBED."
                );
            }
        } else {
            run_tauri_build_without_manifest();
        }
    }

    #[cfg(not(windows))]
    {
        let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
        if target_os == "windows" {
            let res = std::panic::catch_unwind(|| {
                run_tauri_build_without_manifest();
            });
            if res.is_err() {
                println!(
                    "cargo:warning=Skipped Windows .rc resource compilation on Linux host (llvm-rc not installed); full icon & manifest embedding runs on Windows."
                );
            }
        } else {
            tauri_build::build();
        }
    }
}
