//! Elevation is always LOCAL-CONSENT-BASED.
//!
//! Windows' Secure Desktop (where UAC prompts render) and macOS's TCC
//! permission system (Accessibility / Screen Recording) are both built so
//! that remote or synthetically-injected input cannot approve them. That's
//! not a gap in this codebase -- it's the OS stopping exactly this class of
//! software from silently self-elevating on a machine nobody is physically
//! sitting at. Every function here either:
//!
//!   (a) asks the OS to show its own native, physically-local consent UI
//!       (UAC dialog / macOS admin-credential dialog / PolicyKit prompt),
//!       which only the person at the keyboard can answer, or
//!   (b) checks/opens the relevant permission pane so the local user can
//!       grant it themselves.
//!
//! Nothing here attempts to draw into, click through, or otherwise drive
//! those dialogs programmatically. A remote client can only ever *request*
//! elevation (see network.rs `elevation_request`); approval always happens
//! on the host's own screen.

use serde::Serialize;

#[derive(Debug, Serialize)]
pub struct ElevationResult {
    pub granted: bool,
    pub message: String,
}

/// Triggers the OS-native elevation prompt on the host machine. Must only
/// be called after: (1) the host's "Allow Control Elevation" toggle is on,
/// and (2) the host user has approved the incoming request in-app -- both
/// gates live in network.rs before this is ever reached.
pub async fn request_os_elevation() -> ElevationResult {
    #[cfg(target_os = "windows")]
    {
        windows_impl::elevate()
    }
    #[cfg(target_os = "macos")]
    {
        macos_impl::elevate().await
    }
    #[cfg(target_os = "linux")]
    {
        linux_impl::elevate().await
    }
    #[cfg(target_os = "android")]
    {
        // A normal (unrooted) Android app has no analogue of UAC/sudo/
        // pkexec to escalate through -- app sandboxing means there's no
        // "ask the OS to grant more privilege" step at all. A rooted
        // device is a pre-existing, user-controlled state entirely outside
        // this app; we don't detect or attempt to use root, since that
        // shades into privilege-escalation-exploit territory rather than
        // the consent-based elevation this module implements everywhere
        // else. So this is always a clean no.
        ElevationResult {
            granted: false,
            message: "Elevation has no equivalent on Android; this build does not attempt it"
                .into(),
        }
    }
}

#[cfg(target_os = "windows")]
mod windows_impl {
    use super::ElevationResult;
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::Shell::{ShellExecuteExW, SHELLEXECUTEINFOW, SEE_MASK_NOCLOSEPROCESS};
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    use windows::core::PCWSTR;

    fn wide(s: &str) -> Vec<u16> {
        std::ffi::OsStr::new(s)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    /// Spawns a small elevated helper via `ShellExecuteExW` with the
    /// "runas" verb. This is the standard, documented way to trigger UAC
    /// from a running process (see Microsoft's own "Elevate through
    /// ShellExecute" guidance) -- Windows itself pops the consent dialog on
    /// the Secure Desktop; we never touch that surface directly.
    ///
    /// Replace `helper.exe` / its arguments with whatever elevated
    /// maintenance task you actually need to run (installing the
    /// unattended-access service, applying an update, etc.). By design this
    /// does not hand the remote client an arbitrary elevated shell.
    pub fn elevate() -> ElevationResult {
        let exe = wide("helper.exe");
        let params = wide("--elevated-task");
        let verb = wide("runas");

        let mut info = SHELLEXECUTEINFOW {
            cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_NOCLOSEPROCESS,
            hwnd: HWND(std::ptr::null_mut()),
            lpVerb: PCWSTR(verb.as_ptr()),
            lpFile: PCWSTR(exe.as_ptr()),
            lpParameters: PCWSTR(params.as_ptr()),
            nShow: SW_SHOWNORMAL.0,
            ..Default::default()
        };

        let ok = unsafe { ShellExecuteExW(&mut info) };
        match ok {
            Ok(()) => ElevationResult {
                granted: true,
                message: "UAC prompt shown on host; awaiting local approval".into(),
            },
            Err(e) => {
                // ERROR_CANCELLED (1223) means the person at the host
                // clicked "No" -- that's a legitimate, expected outcome,
                // not a bug.
                let cancelled = e.code().0 as u32 == 1223;
                ElevationResult {
                    granted: false,
                    message: if cancelled {
                        "Elevation declined on host".into()
                    } else {
                        format!("Elevation failed: {e}")
                    },
                }
            }
        }
    }
}

#[cfg(target_os = "macos")]
mod macos_impl {
    use super::ElevationResult;
    use tokio::process::Command;

    /// Uses `osascript ... with administrator privileges`, which shows
    /// macOS's own native admin-credential dialog, locally, on the host.
    /// AppleScript is the standard, Apple-documented way to request that
    /// dialog from an app; there is no API that grants admin rights
    /// without it.
    pub async fn elevate() -> ElevationResult {
        let script = r#"do shell script "true" with administrator privileges with prompt "A remote support session is requesting elevated access.""#;
        let output = Command::new("osascript").arg("-e").arg(script).output().await;

        match output {
            Ok(out) if out.status.success() => ElevationResult {
                granted: true,
                message: "Administrator credentials approved on host".into(),
            },
            Ok(_) => ElevationResult {
                granted: false,
                message: "Elevation declined or credentials incorrect on host".into(),
            },
            Err(e) => ElevationResult {
                granted: false,
                message: format!("Could not invoke elevation prompt: {e}"),
            },
        }
    }

    /// Accessibility (needed for input injection) can only be *checked* and
    /// *prompted for* -- it can never be pre-granted programmatically, and
    /// it is deliberately unreachable for sandboxed apps. Call this from a
    /// small Swift/Obj-C shim (or the `accessibility-sys` / `objc2`
    /// crates); left as a stub here since it requires linking
    /// ApplicationServices.framework, which only exists on a real macOS
    /// build host.
    ///
    /// ```swift
    /// let opts = [kAXTrustedCheckOptionPrompt.takeUnretainedValue() as String: true] as CFDictionary
    /// AXIsProcessTrustedWithOptions(opts)
    /// ```
    pub fn accessibility_permission_hint() -> &'static str {
        "Open System Settings > Privacy & Security > Accessibility and enable this app. \
         macOS requires this to be granted locally and will not show the prompt again \
         once dismissed -- add the app manually if AXIsProcessTrustedWithOptions doesn't \
         re-trigger it."
    }

    /// Same story for Screen Recording, via `CGRequestScreenCaptureAccess()`.
    /// Note this call returns immediately and does NOT block until the user
    /// responds -- poll `CGPreflightScreenCaptureAccess()` afterward rather
    /// than assuming success.
    pub fn screen_recording_permission_hint() -> &'static str {
        "Open System Settings > Privacy & Security > Screen Recording and enable this app, \
         then relaunch it -- macOS only applies this permission after a restart."
    }
}

#[cfg(target_os = "linux")]
mod linux_impl {
    use super::ElevationResult;
    use tokio::process::Command;

    /// `pkexec` shows PolicyKit's native graphical authentication prompt,
    /// locally, on the host's own session -- the X11/Wayland equivalent of
    /// the same boundary UAC and macOS's admin dialog enforce. Requires
    /// PolicyKit (present by default on most desktop distros) and a
    /// `.policy` action definition for anything beyond a trivial command.
    pub async fn elevate() -> ElevationResult {
        let output = Command::new("pkexec")
            .arg("/bin/true")
            .output()
            .await;

        match output {
            Ok(out) if out.status.success() => ElevationResult {
                granted: true,
                message: "Elevation approved on host via PolicyKit".into(),
            },
            Ok(_) => ElevationResult {
                granted: false,
                message: "Elevation declined on host, or pkexec unavailable".into(),
            },
            Err(e) => ElevationResult {
                granted: false,
                message: format!("Could not invoke pkexec: {e}"),
            },
        }
    }

    /// `enigo`'s input backend needs either root or membership of the
    /// `input` group to open `/dev/uinput`. Unlike Windows/macOS this is a
    /// one-time local setup step, not something requested per-session:
    /// `sudo usermod -aG input $USER` (then log out/in), or ship a udev
    /// rule granting the app's group access to `/dev/uinput`.
    pub fn uinput_permission_hint() -> &'static str {
        "Add this user to the 'input' group (sudo usermod -aG input $USER, then re-login), \
         or install a udev rule granting /dev/uinput access, so mouse/keyboard simulation \
         works without running the whole app as root."
    }
}
