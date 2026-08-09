//! Android bridge.
//!
//! MediaProjection-based screen capture lives in Kotlin (staged under
//! `android/` in this repo -- see the README for how to fold it into
//! `gen/android` after `cargo tauri android init`, which this environment
//! has no way to run or verify). This module is the Rust-side half: it
//! asks the Kotlin plugin to start/stop capture, and receives frames back
//! from it via `submit_mobile_frame`, feeding them into the same
//! `HostState.frame_tx` broadcast channel `capture.rs` uses on desktop --
//! `network.rs` never needs to know which platform a frame came from.
//!
//! Deliberately NOT here: a bridge for remote-triggered input injection via
//! AccessibilityService. See `input.rs`'s `android_stub` module for the
//! reasoning, and the README's Android section for how to add it if you
//! decide the extra local-consent layer described there is worth building.

use crate::session::HostState;
use serde::{Deserialize, Serialize};
use tauri::plugin::{Builder as PluginBuilder, TauriPlugin};
use tauri::{AppHandle, Manager, Runtime};

#[cfg(target_os = "android")]
use tauri::plugin::PluginHandle;

const PLUGIN_IDENTIFIER: &str = "app.tauri.remoteaccess";

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct StartCaptureArgs {
    jpeg_quality: u8,
}

#[derive(Deserialize)]
struct StartCaptureResponse {
    screen_w: i32,
    screen_h: i32,
}

#[cfg(target_os = "android")]
pub struct MobileBridge<R: Runtime>(PluginHandle<R>);

#[cfg(target_os = "android")]
impl<R: Runtime> MobileBridge<R> {
    /// Calls into Kotlin's `RemoteAccessPlugin.startCapture`, which shows
    /// the MediaProjection consent dialog (required fresh every session as
    /// of Android 14 -- the system enforces this, this code can't skip
    /// it), then starts the foreground capture service on approval.
    fn start_capture(&self, jpeg_quality: u8) -> Result<(i32, i32), String> {
        let res: StartCaptureResponse = self
            .0
            .run_mobile_plugin("startCapture", StartCaptureArgs { jpeg_quality })
            .map_err(|e| e.to_string())?;
        Ok((res.screen_w, res.screen_h))
    }

    fn stop_capture(&self) -> Result<(), String> {
        self.0
            .run_mobile_plugin::<()>("stopCapture", ())
            .map_err(|e| e.to_string())
    }
}

#[cfg(target_os = "android")]
fn init<R: Runtime>(
    app: &AppHandle<R>,
    api: tauri::plugin::PluginApi<R, ()>,
) -> Result<MobileBridge<R>, String> {
    let handle = api
        .register_android_plugin(PLUGIN_IDENTIFIER, "RemoteAccessPlugin")
        .map_err(|e| e.to_string())?;
    let _ = app; // reserved for future setup that needs the app handle
    Ok(MobileBridge(handle))
}

/// Registered unconditionally via `.plugin(mobile::init_plugin())` in
/// lib.rs; on desktop targets the setup closure below is a no-op, so this
/// compiles and does nothing rather than needing a separate call site per
/// platform.
pub fn init_plugin<R: Runtime>() -> TauriPlugin<R> {
    PluginBuilder::new("mobile-bridge")
        .setup(|_app, _api| {
            #[cfg(target_os = "android")]
            {
                let bridge = init(_app, _api)?;
                _app.manage(bridge);
            }
            Ok(())
        })
        .build()
}

/// Starts Android screen capture and wires it into the existing broadcast
/// pipeline. Called from `start_hosting` in lib.rs instead of
/// `capture::run_capture_loop` when `target_os = "android"`.
#[cfg(target_os = "android")]
pub async fn start_mobile_capture<R: Runtime>(
    app: AppHandle<R>,
    host: HostState,
) -> Result<(i32, i32), String> {
    let bridge = app.state::<MobileBridge<R>>();
    let quality = host.quality.read().await.jpeg_quality;
    let (w, h) = bridge.start_capture(quality)?;
    host.capture_active.store(true, std::sync::atomic::Ordering::Relaxed);
    Ok((w, h))
}

#[cfg(target_os = "android")]
pub fn stop_mobile_capture<R: Runtime>(app: &AppHandle<R>) -> Result<(), String> {
    app.state::<MobileBridge<R>>().stop_capture()
}

/// Tauri command the frontend calls after receiving a `mobile-frame` event
/// triggered by the Kotlin plugin (see android/.../RemoteAccessPlugin.kt).
/// Kept as a plain command reachable from JS -- rather than a more direct
/// Kotlin-to-Rust channel -- because this is the better-documented, lower-
/// risk path; see the README for the tradeoff.
#[tauri::command]
pub async fn submit_mobile_frame(
    host: tauri::State<'_, HostState>,
    jpeg_base64: String,
) -> Result<(), String> {
    use base64::Engine;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(jpeg_base64)
        .map_err(|e| e.to_string())?;
    let _ = host.frame_tx.send(std::sync::Arc::new(bytes));
    Ok(())
}
