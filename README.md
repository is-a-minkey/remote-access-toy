# Remote Access

A lightweight, cross-platform remote access / remote support desktop app
(Tauri + Rust). One binary acts as either the **host** (the machine being
viewed/controlled) or the **client** (the viewer), switchable from the same
UI, the same way TeamViewer/AnyDesk/RustDesk work.

## Architecture

```
┌─────────────────────────── HOST ───────────────────────────┐        ┌────────────────────────── CLIENT ──────────────────────────┐
│                                                              │        │                                                              │
│  capture.rs        session.rs           input.rs            │        │  main.js (canvas viewer + toolbar)                          │
│  screen -> JPEG     ID + passcode        enigo mouse/kbd     │        │                                                              │
│      │              connected clients        ▲              │        │        ▲                        │                          │
│      ▼                    │                   │              │        │        │ frames (binary)        │ input / ctrl+alt+del /     │
│  network.rs  ── broadcasts frames ────────────┘              │        │        │                        │ elevation_request          │
│  WebSocket    ── applies input events ────────────────────── │◄──────►│  network.rs (client mode)  ──────┘                          │
│  server       ── gates elevation_request                     │  ws:// │  WebSocket client                                           │
│      │                                                        │        │        │                                                     │
│      ▼                                                        │        │        ▼                                                     │
│  elevation.rs: OS-native prompt, LOCAL APPROVAL ONLY          │        │  elevation_result / connect_accepted / etc.                 │
└──────────────────────────────────────────────────────────────┘        └──────────────────────────────────────────────────────────────┘
```

- **Transport**: one WebSocket connection per client. JSON text frames for
  control messages (auth, input, elevation, quality), binary frames for
  JPEG screen frames.
- **Auth**: session-scoped 9-digit connection ID + 6-digit passcode,
  regenerated every time hosting starts (not a reusable static credential).
  Capped auth attempts per connection. "Require manual approval for new
  connections" (on by default) means even a correct passcode only gets a
  client as far as a host-side Accept/Reject prompt.
- **Frame delivery** to the webview currently goes through a Tauri event
  with base64 payload, for simplicity. At higher FPS/resolution, swap this
  for Tauri's custom-protocol/raw-IPC path to skip the base64 overhead, or
  move to a proper WebRTC media track.

## Security model (please read before shipping this anywhere)

**Elevation is always approved locally, on the host, never remotely.**
Windows' Secure Desktop (where UAC prompts render) and macOS's TCC
permission system (Accessibility / Screen Recording) are both built so that
remote or synthetically-injected input cannot drive them. That's not a gap
in this codebase to work around -- it's the OS stopping exactly this class
of software from silently self-elevating on a machine nobody is physically
at. This project doesn't fight that boundary:

- A client can only ever *request* elevation. The host's "Allow control
  elevation" toggle gates whether that request is even considered.
- If allowed, the actual consent UI -- Windows UAC, macOS's admin-password
  dialog, or Linux's PolicyKit prompt -- is the OS's own native dialog,
  triggered via `ShellExecuteExW(lpVerb="runas")` / `osascript ... with
  administrator privileges` / `pkexec`. It renders on the host's own
  screen and only the person physically there can answer it.
- `Ctrl+Alt+Del` is real (`SendSAS` on Windows), not simulated -- Windows
  ignores synthetic SAS for the same reason. `SendSAS` itself only works
  from a process allowed to raise it (see `input.rs`); a normal per-user
  process, even elevated, cannot call it. That's the tradeoff for
  *unattended* access -- see below.
- Every session shows on the host: a live connection indicator, an entry
  in "Connected clients," and (by default) an Accept/Reject prompt before
  a passcode-correct client is let in at all.

**Unattended access.** If you need elevation / Ctrl+Alt+Del to work with
nobody sitting at the host, the standard pattern (same one TeamViewer's
"Install as service" and AnyDesk's "unattended access" use) is to install
the app as a platform service *once*, with a real local admin's consent at
install time, so it already runs with the necessary rights continuously.
That's a deliberately separate, explicit step from this MVP -- adding an
"Install as service" action is the natural next feature; wire it to
`elevation::request_os_elevation()` for the one-time admin consent, then a
platform service installer (`sc.exe create` / a `launchd` plist / a
`systemd` unit) for the persistent part.

**Responsible use.** Only use this against machines you own or are
explicitly authorized to access -- unauthorized remote access to someone
else's computer is illegal in most jurisdictions (e.g. the U.S. Computer
Fraud and Abuse Act, UK Computer Misuse Act).

## Connecting via a `.bat` file

The client can be launched pre-connected: `RemoteAccess.exe --connect
<address> --passcode <passcode>` fills in and submits the same "Connect to
a remote machine" form a person would otherwise type into by hand. Useful
as a saved shortcut to a machine you personally connect to often -- the
same idea as an `.rdp` file or a saved SSH host, just implemented as a
`.bat` instead of a custom file association. A template is at
`scripts/connect-example.bat`; the "Generate .bat shortcut" button on the
Connect tab writes the same thing out for whatever's currently in the
address/passcode fields.

**What this does and doesn't change.** It's a data-entry shortcut for the
*client* side only -- it calls the exact same `connect_to_remote` command
the button does. It does not start hosting, does not touch
`require_connection_approval`, and does not run before the app window
exists. Every host-side gate (passcode check, the connection-approval
banner, the visible session indicator) applies exactly as if the address
and passcode had been typed in by hand, because as far as the host is
concerned, they were -- the host has no way to tell a CLI-launched
connection from a manually-typed one, by design.

**Worth knowing if you hand this file to someone else, or keep it around:**
the passcode is plaintext in the file, though it's a soft-expiring secret
rather than a standing one -- sessions regenerate their passcode every
time hosting (re)starts (see "Security model" above), so a stale copy just
fails the passcode check rather than granting access. This is meant for
*your own* reuse (a shortcut to a machine you manage), not as a file to
send someone else so they can "just click this to get help" -- that
pattern (run this file and someone else gets access to your screen) is
also the social-engineering script tech-support scams use, and nothing
about the mechanism here can tell those two situations apart. If you're
building an actual unattended-support product around this, that
distinction needs to live in your onboarding/distribution process, not in
the client's willingness to accept `--connect`/`--passcode`.

The same two flags work identically on macOS/Linux; swap the `.bat` for a
`.sh` (`chmod +x`) or a macOS `.command` file with the same
`"$(dirname "$0")/RemoteAccess" --connect ... --passcode ...` line.

## Android

The same app compiles for Android via Tauri's mobile support. Both roles
work, but asymmetrically:

- **Client (viewer/controller of some other host)**: fully supported,
  no caveats. It's the same Rust networking/input code as desktop --
  `network.rs`, `ClientHandle`, `send_input_event` -- with touch events in
  `main.js` mapped onto the same `mouse_move`/`mouse_button` messages a
  mouse would send. An Android phone used to help someone on their PC
  works the same way the desktop client does.
- **Host (Android device being viewed/controlled)**: screen sharing is
  fully implemented (MediaProjection, foreground-service-backed, wired
  into the same `HostState.frame_tx` broadcast desktop capture uses).
  Remote **input control** is deliberately not wired up -- see below.

### Why remote input control isn't wired up on Android

Desktop input simulation and Android's equivalent aren't the same kind of
capability, risk-wise, even though they look symmetric from the outside.

On desktop, `enigo` is an OS-sanctioned, broadly-available capability with
a huge legitimate remote-support install base, and the sensitive part
(elevation) still has a hard OS backstop no matter what this codebase
does: Windows will not let injected input approve a UAC prompt, full stop.
Android's equivalent capability -- `AccessibilityService.dispatchGesture`,
used to inject taps/swipes system-wide -- has no equivalent backstop.
Enabling it is a one-time grant; every gesture after that is dispatched
programmatically with **no further per-action OS consent**. That's exactly
the shape of the dominant real-world Android malware technique (banking
trojans and device-takeover RATs overwhelmingly use accessibility-service
gesture injection driven by a remote command channel, which is mechanically
what this feature would be), and unlike the desktop case, there's no OS
enforcement backstopping it once granted -- only whatever this codebase
chooses to do, which a modified build can simply not do.

So this repo ships the parts of that story that are unambiguous:
`RemoteAccessAccessibilityService.kt` is registered (it satisfies Android's
requirements for an accessibility service to exist) but its lifecycle
methods are empty, and `input.rs`'s Android stub always returns an error
rather than silently no-op-ing. If you want to build the real thing, a
reasonable version would add, on top of the OS-level grant: a session-scoped
local toggle (separate from the one-time Accessibility Settings grant),
a non-dismissible on-screen indicator for as long as gesture injection is
possible, and -- if you intend to distribute this to anyone other than
yourself -- going through Google Play's accessibility-usage review, which
is the actual mechanism that makes TeamViewer's and AnyDesk's Android apps
different from the malware that uses the same API.

### Architecture

```
Kotlin (gen/android)                          Rust (src-tauri/src)
─────────────────────                          ─────────────────────
RemoteAccessPlugin.kt  ── startCapture ────►    mobile.rs (MobileBridge)
  │ MediaProjection consent dialog                │
  │ (system-enforced, fresh every session)         │ run_mobile_plugin(...)
  ▼                                                ▼
ScreenCaptureService.kt                        start_hosting() branches
  foreground service, VirtualDisplay,          here instead of calling
  ImageReader → JPEG                            capture::run_capture_loop
  │                                                │
  │ trigger("mobile-frame", base64)                │
  ▼                                                ▼
main.js listens for "mobile-frame"  ── invoke ► submit_mobile_frame
                                                    │
                                                    ▼
                                          HostState.frame_tx (same
                                          broadcast desktop capture.rs
                                          uses -- network.rs doesn't know
                                          or care which platform a frame
                                          came from)
```

### Building

`cargo tauri android init` (not run here -- see "Validation gap" below)
generates `src-tauri/gen/android`, a full Android Studio/Gradle project.
This repo's `android-staging/` holds the hand-written pieces on top of
that generated scaffold -- copy them in after running init:

```bash
npm install
cargo tauri android init
cp -r android-staging/app/src/main/java/com/example/remoteaccess \
  src-tauri/gen/android/app/src/main/java/com/example/
mkdir -p src-tauri/gen/android/app/src/main/res/xml
cp android-staging/app/src/main/res/xml/accessibility_service_config.xml \
  src-tauri/gen/android/app/src/main/res/xml/
# Then hand-merge AndroidManifest-additions.xml into
# gen/android/app/src/main/AndroidManifest.xml, and strings-additions.xml
# into gen/android/app/src/main/res/values/strings.xml.

cargo tauri android dev     # deploy to a device/emulator with live reload
cargo tauri android build --apk
```

For a one-command local or CI build that also merges the staged Android
fragments, compiles the APK, downloads `uber-apk-signer` from GitHub, then
zipaligns and signs the result, run:

```bash
npm run android:apk
```

By default the script creates a local development keystore under
`src-tauri/gen/android/remote-access-release.jks`. For release signing, set
`ANDROID_KEYSTORE`, `ANDROID_KEY_ALIAS`, `ANDROID_STORE_PASSWORD`, and
`ANDROID_KEY_PASSWORD` before running it. The signed APK is written to
`dist/android/`. The `.github/workflows/build.yml` `build-android` job uses
the same script on a GitHub-hosted runner with Android SDK/Gradle available.

### Validation gap

Nothing Android-specific here was compiled or run. This sandbox has no
Android SDK/NDK, and getting one isn't just a missing-package problem:

- The Android Gradle Plugin (needed for any Kotlin/Gradle compilation)
  resolves from Google's Maven repo, which isn't reachable from here.
- For the Rust/NDK side specifically, GitHub has real options --
  [`topjohnwu/ondk`](https://github.com/topjohnwu/ondk) is a legitimate,
  actively-maintained x86_64-Linux-hosted repackage with a rustup-linkable
  toolchain -- but it needs a **nightly** Rust toolchain plus `-Z
  build-std` to compile `std` for the target, and nightly Rust hits the
  same wall `rustup` itself does here (its distribution isn't reachable
  from this sandbox either).
- `lzhiyong/termux-ndk`, otherwise a good prebuilt NDK, is explicitly
  aarch64-host-only (built to run inside Termux on an Android device
  itself), not usable from an x86_64 sandbox.

So treat `mobile.rs`'s plugin-registration code and everything under
`android-staging/` as written-from-documentation, not compiler-checked --
more so than the Windows/macOS-specific desktop code, which is at least
plain Rust a human can read for type errors even without a compiler for
that target. Specifically worth double-checking against Tauri's current
official plugin examples before relying on it: the `@ActivityCallback`
signature in `RemoteAccessPlugin.kt` (the MediaProjection consent dialog
needs an activity-result round trip, and that's the fiddliest part of
Tauri's mobile plugin API surface), and whether a Kotlin class placed
directly under the generated `app` module (rather than scaffolded as its
own separate plugin crate via `cargo tauri plugin new`) is actually
discovered by `register_android_plugin`'s reflection -- that's an
assumption in this design, not something confirmed against a real build.

## What's implemented

- Screen capture (primary monitor) via `xcap`, JPEG-encoded, broadcast to
  all connected clients at a host-controlled FPS/quality.
- Mouse (move/click/scroll) + keyboard simulation via `enigo`.
- `Ctrl+Alt+Del` via `SendSAS` on Windows.
- Consent-gated elevation on all three OSes (see above).
- Pairing by connection ID + passcode, with a connection-approval banner,
  brute-force attempt cap, and one-click disconnect per client.
- Packaging config for Windows (NSIS + manifest), macOS (dmg/app +
  entitlements), Linux (deb + AppImage), plus a GitHub Actions workflow
  that builds all three (see below for why that matters).
- Android: full client (viewer/controller) role; host-role screen sharing
  via MediaProjection. See the Android section below for what's
  deliberately not included on the host side, and why.
- CLI-launchable client (`--connect`/`--passcode`) for `.bat`/shortcut-based
  connecting, plus an in-app generator for the shortcut file. See
  "Connecting via a `.bat` file" above.

## What's intentionally out of scope for this MVP

- **Multi-monitor selection** -- streams monitor 0 (primary) only; `xcap`
  already enumerates every display, so this is a UI + wire-protocol
  addition (`monitor_index`), not a capture-layer one.
- **NAT traversal** -- `connect_to_remote` dials a WebSocket URL directly.
  Fine on a LAN or with port-forwarding; real internet-facing use wants a
  relay/signaling server or WebRTC + STUN/TURN in front of it.
- **TLS** -- wire everything through `wss://` (and a reverse proxy or
  native TLS listener) before this touches an untrusted network. Plain
  `ws://` here is LAN/dev-only.
- **Clipboard sync, file transfer** -- not requested; straightforward
  additions to the same message protocol if you want them.

## Building

```bash
npm install
npx tauri icon path/to/a-1024x1024-source.png   # generates src-tauri/icons/* -- tauri.conf.json expects them and build fails without this
npm run dev      # tauri dev, live reload
npm run build     # tauri build, produces installers under src-tauri/target/release/bundle
```

### You cannot produce all three installers from one machine

This isn't a limitation of this project specifically -- it's true of any
native cross-platform Tauri/Electron app. `.app`/`.dmg` bundling needs
Apple's toolchain (and codesigning needs an actual Apple Developer
certificate); the NSIS Windows installer wants to run on Windows; `.deb`/
`.AppImage` want Linux. The `.github/workflows/build.yml` in this repo
runs the real build on `windows-latest` / `macos-latest` / `ubuntu-22.04`
GitHub-hosted runners via [`tauri-action`](https://github.com/tauri-apps/tauri-action)
and uploads all three as a draft release -- that's the standard way real
Tauri projects (RustDesk included) solve this, not a workaround specific
to this scaffold.

### Linux build prerequisites (also in the CI workflow)

```bash
sudo apt-get install libwebkit2gtk-4.1-dev libgtk-3-dev libappindicator3-dev \
  librsvg2-dev libssl-dev libxdo-dev patchelf build-essential
```

### A note on Rust toolchains

Use a current **rustup**-installed toolchain, not your distro's packaged
`rustc`/`cargo`. While building this, an apt-installed rustc 1.75 failed
on several transitive dependencies (parts of the `image`/`xcap` codec
chain) that now require `edition2024`, i.e. rustc 1.85+. `rust-version =
"1.85"` in `Cargo.toml` reflects that. If `rustup` isn't installed:
`curl --proto '=https' --tls-v1.2 -sSf https://sh.rustup.rs | sh`.

### macOS: Accessibility & Screen Recording

Neither can be pre-granted, by entitlement, sudo, or MDM outside a managed
fleet -- they're TCC-gated and require one local click each, the first
time the app requests them:

1. Screen Recording: `CGRequestScreenCaptureAccess()` triggers the system
   prompt; it returns immediately without waiting for the answer, so poll
   `CGPreflightScreenCaptureAccess()` afterward. The permission only takes
   effect after relaunching the app.
2. Accessibility (needed for `enigo` to inject input):
   `AXIsProcessTrustedWithOptions` with the prompt option, or send the
   person to System Settings > Privacy & Security > Accessibility
   directly if the prompt doesn't reappear (macOS only shows it once).

Both APIs live in `ApplicationServices.framework` / `CoreGraphics`, so they
need a small Swift/Obj-C shim or the `objc2`/`core-graphics` crates --
stubbed with the exact calls in `elevation.rs`'s `macos_impl` module.

### Linux: input permissions

`enigo`'s Linux backend needs `/dev/uinput` access:
`sudo usermod -aG input $USER` (then re-login), or ship a udev rule.

## Signing & notarization

Not configured here (needs your own certificates). For releases via the
included CI workflow, add: `TAURI_SIGNING_PRIVATE_KEY` (updater),
`APPLE_CERTIFICATE` / `APPLE_SIGNING_IDENTITY` (macOS codesign), `APPLE_ID`
/ `APPLE_PASSWORD` / `APPLE_TEAM_ID` (macOS notarization) as repo secrets --
see the comments in `.github/workflows/build.yml`.

## Validation notes

`capture.rs`, `input.rs`, `session.rs`, and the wire protocol in
`network.rs` were checked against real, current crate releases (`enigo
0.2.1`, `tokio-tungstenite 0.24`, `serde`/`serde_json`) in an isolated
scratch crate, including a full compile + run of the trickiest bit -- the
internally-tagged `InputEvent` nested inside the internally-tagged
`ClientToHost` enum -- round-tripped through real `serde_json` encode/decode.
The Tauri glue (`main.rs` commands, `AppHandle::emit`, `State<T>`) and the
Windows/macOS-only branches of `elevation.rs` could not be compiled in this
environment (no GUI toolchain / not the target OS); they're written against
current, documented APIs but haven't seen a compiler, so build them first
and skim for typos before you rely on them. Android has its own, larger
validation gap -- see the Android section above.
