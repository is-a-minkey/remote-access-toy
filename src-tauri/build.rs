fn main() {
    // On Windows we embed a custom manifest so the app declares its execution
    // level explicitly instead of relying on Tauri's default.
    //
    // We deliberately ship `asInvoker` (run as a normal user), NOT
    // `requireAdministrator`. Two reasons:
    //
    //   1. UX/architecture: this app runs as a regular process and only asks
    //      the OS for elevation on-demand, when the "Elevate" action is used
    //      (see src/elevation.rs). Forcing requireAdministrator would mean the
    //      app -- and the UAC prompt -- pop on every single launch, even for
    //      a plain viewing session.
    //   2. It's the only version of this app that will actually run: several
    //      real Tauri bug reports show `requireAdministrator` manifests
    //      failing to launch post-install unless the Common Controls
    //      dependency below is also declared, so we include it.
    #[cfg(target_os = "windows")]
    {
        let mut windows = tauri_build::WindowsAttributes::new();
        windows = windows.app_manifest(include_str!("windows-app-manifest.xml"));
        tauri_build::try_build(tauri_build::Attributes::new().windows_attributes(windows))
            .expect("failed to run tauri-build with custom Windows manifest");
    }

    #[cfg(not(target_os = "windows"))]
    {
        tauri_build::build();
    }
}
