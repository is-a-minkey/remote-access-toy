use crate::session::HostState;
use std::io::Cursor;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

/// Runs until `state.capture_active` is set to false. Captures the primary
/// monitor, encodes each frame as JPEG, and broadcasts it to every connected
/// client. Spawn this as its own tokio task when hosting starts.
///
/// We use the `xcap` crate rather than hand-rolling FFI to each platform's
/// native capture API. Under the hood it still calls the APIs the spec
/// asked for -- Desktop Duplication API on Windows, ScreenCaptureKit /
/// CGDisplayStream on macOS, X11/XShm or PipeWire on Linux -- but through a
/// maintained, memory-safe binding instead of hand-written `unsafe` COM/FFI
/// interop for three different platforms, which is where this class of app
/// most often grows exploitable bugs.
pub async fn run_capture_loop(state: HostState) {
    loop {
        if !state.capture_active.load(Ordering::Relaxed) {
            tokio::time::sleep(Duration::from_millis(200)).await;
            continue;
        }

        let quality = *state.quality.read().await;
        let frame_interval = Duration::from_millis(1000 / quality.fps.max(1) as u64);
        let started = std::time::Instant::now();

        match capture_and_encode(quality.jpeg_quality) {
            Ok(jpeg_bytes) => {
                // A send error just means there are currently no
                // subscribers (no connected clients) -- not fatal.
                let _ = state.frame_tx.send(Arc::new(jpeg_bytes));
            }
            Err(err) => {
                tracing::warn!("capture failed: {err}");
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
        }

        let elapsed = started.elapsed();
        if elapsed < frame_interval {
            tokio::time::sleep(frame_interval - elapsed).await;
        }
    }
}

fn capture_and_encode(jpeg_quality: u8) -> Result<Vec<u8>, String> {
    // Blocking capture + encode; called from an async loop but each call is
    // short (single-digit ms to low tens of ms at 1080p), so we accept the
    // brief block rather than spawn_blocking for every frame. If you push
    // resolution/FPS up, move this into `tokio::task::spawn_blocking`.
    let monitors = xcap::Monitor::all().map_err(|e| e.to_string())?;
    let monitor = monitors
        .iter()
        .find(|m| m.is_primary().unwrap_or(false))
        .or_else(|| monitors.first())
        .ok_or("no monitor found")?;

    let rgba = monitor.capture_image().map_err(|e| e.to_string())?;

    // xcap hands back an RGBA buffer; JPEG has no alpha channel and the
    // encoder rejects Rgba8 input outright, so convert first. Going through
    // DynamicImage (rather than calling write_with_encoder on the
    // ImageBuffer directly) targets the one code path in the `image` crate
    // that's been stable across versions.
    let rgb = image::DynamicImage::ImageRgba8(rgba).to_rgb8();

    let mut buf = Cursor::new(Vec::new());
    let encoder =
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, jpeg_quality.clamp(10, 95));
    image::DynamicImage::ImageRgb8(rgb)
        .write_with_encoder(encoder)
        .map_err(|e| e.to_string())?;

    Ok(buf.into_inner())
}

/// Extension point: `xcap::Monitor::all()` already gives you every attached
/// display. This project streams monitor 0 (primary) to keep the wire
/// protocol simple; to support monitor selection, add a `monitor_index` to
/// `QualitySettings` and thread it through here and into the client's
/// toolbar UI.

/// Called once by `start_hosting` (desktop path) to populate
/// `HostState.screen_size`. Not re-queried per connection/input event.
pub fn primary_screen_size() -> (i32, i32) {
    xcap::Monitor::all()
        .ok()
        .and_then(|monitors| {
            monitors
                .iter()
                .find(|m| m.is_primary().unwrap_or(false))
                .or_else(|| monitors.first())
                .and_then(|m| Some((m.width().ok()? as i32, m.height().ok()? as i32)))
        })
        .unwrap_or((1920, 1080))
}
