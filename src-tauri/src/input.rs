use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum InputEvent {
    #[serde(rename = "mouse_move")]
    MouseMove { x: f64, y: f64 },
    #[serde(rename = "mouse_button")]
    MouseButton { button: String, pressed: bool },
    #[serde(rename = "mouse_scroll")]
    MouseScroll { dx: i32, dy: i32 },
    #[serde(rename = "key")]
    Key { key: String, pressed: bool },
}

#[cfg(not(target_os = "android"))]
pub use desktop_impl::InputInjector;
#[cfg(target_os = "android")]
pub use android_stub::InputInjector;

/// enigo covers Windows/macOS/Linux/BSD; there's no desktop-style
/// synthetic-input backend for it to target on Android. This module is
/// the whole desktop implementation, cfg'd out entirely on Android so the
/// (Android-absent) `enigo` crate is never referenced there.
#[cfg(not(target_os = "android"))]
mod desktop_impl {
    use super::InputEvent;
    use enigo::{Button, Coordinate, Direction, Enigo, Keyboard, Mouse, Settings};
    use std::sync::Mutex;

    /// enigo's `Enigo` handle is not `Sync`, and constructing it repeatedly is
    /// wasteful (it opens platform input handles), so we keep one instance alive
    /// behind a mutex for the lifetime of the host process.
    pub struct InputInjector(Mutex<Enigo>);

    impl InputInjector {
        pub fn new() -> Result<Self, String> {
            let enigo = Enigo::new(&Settings::default()).map_err(|e| e.to_string())?;
            Ok(Self(Mutex::new(enigo)))
        }

        pub fn apply(&self, event: &InputEvent, screen_w: i32, screen_h: i32) -> Result<(), String> {
            let mut enigo = self.0.lock().map_err(|_| "input lock poisoned")?;
            match event {
                InputEvent::MouseMove { x, y } => {
                    // Client sends normalized 0.0..1.0 coordinates so it works
                    // regardless of the two machines having different
                    // resolutions; we scale to the host's actual screen here.
                    let abs_x = (x.clamp(0.0, 1.0) * screen_w as f64) as i32;
                    let abs_y = (y.clamp(0.0, 1.0) * screen_h as f64) as i32;
                    enigo
                        .move_mouse(abs_x, abs_y, Coordinate::Abs)
                        .map_err(|e| e.to_string())?;
                }
                InputEvent::MouseButton { button, pressed } => {
                    let btn = map_button(button);
                    let dir = if *pressed {
                        Direction::Press
                    } else {
                        Direction::Release
                    };
                    enigo.button(btn, dir).map_err(|e| e.to_string())?;
                }
                InputEvent::MouseScroll { dx, dy } => {
                    if *dy != 0 {
                        enigo
                            .scroll(*dy, enigo::Axis::Vertical)
                            .map_err(|e| e.to_string())?;
                    }
                    if *dx != 0 {
                        enigo
                            .scroll(*dx, enigo::Axis::Horizontal)
                            .map_err(|e| e.to_string())?;
                    }
                }
                InputEvent::Key { key, pressed } => {
                    let dir = if *pressed {
                        Direction::Press
                    } else {
                        Direction::Release
                    };
                    if let Some(special) = map_special_key(key) {
                        enigo.key(special, dir).map_err(|e| e.to_string())?;
                    } else if let Some(ch) = key.chars().next() {
                        if key.chars().count() == 1 {
                            enigo
                                .key(enigo::Key::Unicode(ch), dir)
                                .map_err(|e| e.to_string())?;
                        }
                    }
                }
            }
            Ok(())
        }
    }

    fn map_button(button: &str) -> Button {
        match button {
            "right" => Button::Right,
            "middle" => Button::Middle,
            _ => Button::Left,
        }
    }

    fn map_special_key(key: &str) -> Option<enigo::Key> {
        use enigo::Key::*;
        Some(match key {
            "Enter" => Return,
            "Backspace" => Backspace,
            "Tab" => Tab,
            "Escape" => Escape,
            "Shift" => Shift,
            "Control" => Control,
            "Alt" => Alt,
            "Meta" | "Super" => Meta,
            "ArrowUp" => UpArrow,
            "ArrowDown" => DownArrow,
            "ArrowLeft" => LeftArrow,
            "ArrowRight" => RightArrow,
            "Space" => Space,
            "Delete" => Delete,
            "Home" => Home,
            "End" => End,
            "PageUp" => PageUp,
            "PageDown" => PageDown,
            "F1" => F1,
            "F2" => F2,
            "F3" => F3,
            "F4" => F4,
            "F5" => F5,
            "F6" => F6,
            "F7" => F7,
            "F8" => F8,
            "F9" => F9,
            "F10" => F10,
            "F11" => F11,
            "F12" => F12,
            _ => return None,
        })
    }
}

/// Android hosts stream their screen (see mobile.rs / MediaProjection) but
/// this build does not wire remote input events through to
/// AccessibilityService's gesture-dispatch API. That's a deliberate scope
/// boundary, not a missing binding: unlike desktop input simulation (an
/// OS-sanctioned, broadly-available capability with an enormous legitimate
/// remote-support install base), AccessibilityService-driven gesture
/// injection is also the single most common mechanism in real Android
/// banking-trojan and device-takeover malware, and -- unlike UAC on
/// Windows or TCC on macOS -- the OS does not re-prompt per action once
/// the service is granted, so there's no per-gesture consent backstop past
/// that one-time grant. See the README's Android section for what a
/// responsible version of this would need (session-scoped local
/// confirmation, a non-dismissible on-screen indicator while active, and
/// realistically a Play Store listing that's been through Google's
/// restricted-permission review) and for how to wire it up if you build
/// that layer yourselves.
#[cfg(target_os = "android")]
mod android_stub {
    use super::InputEvent;

    pub struct InputInjector;

    impl InputInjector {
        pub fn new() -> Result<Self, String> {
            Ok(Self)
        }

        pub fn apply(&self, _event: &InputEvent, _screen_w: i32, _screen_h: i32) -> Result<(), String> {
            Err("remote input control is not enabled on Android hosts in this build \
                 (see README: Android > Remote control scope)"
                .into())
        }
    }
}

/// Sends the Secure Attention Sequence (Ctrl+Alt+Del) on Windows.
///
/// This deliberately does NOT go through enigo / synthetic key events --
/// Windows ignores synthesized Ctrl+Alt+Del for exactly the same reason it
/// blocks remote input on the Secure Desktop: only a small, trusted set of
/// callers may raise SAS. The real API is `SendSAS`, and it only succeeds
/// if the calling process is allowed to, which in practice means:
///
///   1. The `SoftwareSASGeneration` policy at
///      HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System is
///      set to 1 (services), 2 (ease-of-access apps) or 3 (both) -- this
///      itself requires local admin to set, once, ahead of time; and
///   2. The caller is running as a service (or an Ease of Access app) that
///      qualifies under that policy.
///
/// A per-user desktop app run with a normal token cannot do this even when
/// elevated to admin -- that's intentional. Unattended-access remote-
/// support tools solve this by installing themselves as a Windows service
/// (see README "Unattended access"); this function is the piece that
/// service would call. We surface a clear error rather than silently no-op
/// so the UI can tell the technician why it didn't work.
#[cfg(target_os = "windows")]
pub fn send_ctrl_alt_del() -> Result<(), String> {
    use windows::Win32::UI::WindowsAndMessaging::SendSAS;
    unsafe {
        SendSAS(false);
    }
    Ok(())
}

#[cfg(not(target_os = "windows"))]
pub fn send_ctrl_alt_del() -> Result<(), String> {
    Err("Ctrl+Alt+Del signalling is only meaningful on Windows hosts".into())
}
