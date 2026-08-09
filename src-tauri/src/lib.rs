#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(not(target_os = "android"))]
mod capture;
mod elevation;
mod input;
mod mobile;
mod network;
mod session;

use input::{InputEvent, InputInjector};
use network::{ClientHandle, KickSignals, NetworkState, PendingApprovals};
use session::{ConnectedClient, HostState, SessionInfo};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use tauri::{AppHandle, Manager, State};
use tokio::sync::Mutex;
use uuid::Uuid;

const DEFAULT_PORT: u16 = 7878;

/// Single active outbound connection (this app acting as a *client*,
/// viewing someone else's host). Only one at a time in this MVP.
struct ClientSlot(Mutex<Option<ClientHandle>>);

/// `InputInjector::new()` opens platform input handles (X11/uinput on
/// Linux, etc.) and fails without a display or the right permissions.
/// Deferring it to the first `start_hosting` call -- rather than running it
/// unconditionally at app launch -- means a machine that can't initialize
/// input simulation still launches fine for pure client (viewer-only) use;
/// the error only surfaces if and when hosting is actually attempted. (On
/// Android this always succeeds trivially -- see input.rs's android_stub.)
struct InjectorSlot(std::sync::OnceLock<Arc<InputInjector>>);

impl InjectorSlot {
    fn get_or_init(&self) -> Result<Arc<InputInjector>, String> {
        if let Some(existing) = self.0.get() {
            return Ok(existing.clone());
        }
        let created = Arc::new(InputInjector::new()?);
        let _ = self.0.set(created); // fine if another call raced us here
        Ok(self.0.get().expect("just set").clone())
    }
}

/// Lets the client role be launched pre-filled -- e.g. by double-clicking a
/// .bat file -- instead of typing an address/passcode into the form by
/// hand, the same way an .rdp file or a saved SSH host works. This is
/// purely a convenience for data entry: it calls the exact same
/// `connect_to_remote` command the form does, so every host-side gate
/// (passcode check, the connection-approval banner, the visible session
/// indicator) applies exactly as if the address and passcode had been
/// typed in manually. It does not start hosting, does not touch
/// `require_connection_approval`, and does not run anything before the
/// window exists -- if you need something that behaves differently from
/// clicking Connect, that's a different, more sensitive feature than this
/// one, worth its own explicit discussion rather than folding in here.
#[derive(Clone, serde::Serialize)]
struct StartupConnectArgs {
    address: String,
    passcode: String,
}

/// Parses `--connect <address> --passcode <passcode>` from argv. Anything
/// else on the command line (including Tauri/webview-injected flags in dev
/// builds) is ignored rather than rejected.
fn parse_startup_args() -> Option<StartupConnectArgs> {
    let args: Vec<String> = std::env::args().collect();
    let (mut address, mut passcode) = (None, None);
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--connect" if i + 1 < args.len() => {
                address = Some(args[i + 1].clone());
                i += 2;
            }
            "--passcode" if i + 1 < args.len() => {
                passcode = Some(args[i + 1].clone());
                i += 2;
            }
            _ => i += 1,
        }
    }
    Some(StartupConnectArgs {
        address: address?,
        passcode: passcode?,
    })
}

/// Consumed (`.take()`n) rather than just read, so a frontend reload
/// doesn't replay the same auto-connect attempt a second time.
struct StartupArgsSlot(Mutex<Option<StartupConnectArgs>>);

#[tauri::command]
async fn take_startup_connect_args(
    slot: State<'_, StartupArgsSlot>,
) -> Result<Option<StartupConnectArgs>, String> {
    Ok(slot.0.lock().await.take())
}

// ---------------------------------------------------------------------
// Host-role commands
// ---------------------------------------------------------------------

#[tauri::command]
async fn start_hosting(
    app: AppHandle,
    host: State<'_, HostState>,
    pending: State<'_, PendingApprovals>,
    kicks: State<'_, KickSignals>,
    injector: State<'_, InjectorSlot>,
) -> Result<SessionInfo, String> {
    let injector = injector.get_or_init()?;

    let info = session::generate_session();
    {
        let mut session = host.session.write().await;
        *session = Some(info.clone());
    }

    let net_state = NetworkState {
        host: host.inner().clone(),
        app: app.clone(),
        pending: pending.inner().clone(),
        kicks: kicks.inner().clone(),
        injector,
    };

    #[cfg(not(target_os = "android"))]
    {
        let (w, h) = capture::primary_screen_size();
        *host.screen_size.write().await = (w, h);
        let capture_state = host.inner().clone();
        tokio::spawn(capture::run_capture_loop(capture_state));
    }
    #[cfg(target_os = "android")]
    {
        let (w, h) = mobile::start_mobile_capture(app.clone(), host.inner().clone()).await?;
        *host.screen_size.write().await = (w, h);
    }

    let server_state = net_state.clone();
    tokio::spawn(async move {
        if let Err(e) = network::start_host_server(server_state, DEFAULT_PORT).await {
            tracing::error!("host server stopped: {e}");
        }
    });

    Ok(info)
}

#[tauri::command]
async fn stop_hosting(host: State<'_, HostState>, app: AppHandle) -> Result<(), String> {
    // Clearing the session invalidates auth for any *new* incoming
    // connections; existing sessions end when their sockets close. A
    // future iteration could track a cancellation token per accepted
    // connection for immediate teardown of active sessions too.
    let mut session = host.session.write().await;
    *session = None;
    host.capture_active.store(false, Ordering::Relaxed);
    let _ = &app; // only used on Android, kept unconditional so the signature doesn't fork
    #[cfg(target_os = "android")]
    {
        let _ = mobile::stop_mobile_capture(&app);
    }
    Ok(())
}

#[tauri::command]
async fn get_session_info(host: State<'_, HostState>) -> Result<Option<SessionInfo>, String> {
    Ok(host.session.read().await.clone())
}

#[tauri::command]
async fn list_clients(host: State<'_, HostState>) -> Result<Vec<ConnectedClient>, String> {
    Ok(host.clients.lock().await.values().cloned().collect())
}

#[tauri::command]
async fn set_allow_elevation(host: State<'_, HostState>, allow: bool) -> Result<(), String> {
    host.allow_elevation.store(allow, Ordering::Relaxed);
    Ok(())
}

#[tauri::command]
async fn set_require_approval(host: State<'_, HostState>, require: bool) -> Result<(), String> {
    host.require_connection_approval.store(require, Ordering::Relaxed);
    Ok(())
}

#[tauri::command]
async fn respond_to_connection(
    pending: State<'_, PendingApprovals>,
    client_id: String,
    accept: bool,
) -> Result<(), String> {
    let id = Uuid::parse_str(&client_id).map_err(|e| e.to_string())?;
    if let Some(tx) = pending.lock().await.remove(&id) {
        let _ = tx.send(accept);
    }
    Ok(())
}

#[tauri::command]
async fn disconnect_client(kicks: State<'_, KickSignals>, client_id: String) -> Result<(), String> {
    let id = Uuid::parse_str(&client_id).map_err(|e| e.to_string())?;
    if let Some(tx) = kicks.lock().await.remove(&id) {
        let _ = tx.send(());
    }
    Ok(())
}

// ---------------------------------------------------------------------
// Client-role commands (this instance viewing/controlling a remote host)
// ---------------------------------------------------------------------

#[tauri::command]
async fn connect_to_remote(
    app: AppHandle,
    slot: State<'_, ClientSlot>,
    address: String,
    passcode: String,
) -> Result<(), String> {
    let handle = network::connect_to_host(app, address, passcode).await?;
    *slot.0.lock().await = Some(handle);
    Ok(())
}

#[tauri::command]
async fn disconnect_from_host(slot: State<'_, ClientSlot>) -> Result<(), String> {
    *slot.0.lock().await = None;
    Ok(())
}

#[tauri::command]
async fn send_input_event(slot: State<'_, ClientSlot>, event: InputEvent) -> Result<(), String> {
    let guard = slot.0.lock().await;
    match guard.as_ref() {
        Some(handle) => handle.send_input(event),
        None => Err("not connected".into()),
    }
}

#[tauri::command]
async fn send_ctrl_alt_del_signal(slot: State<'_, ClientSlot>) -> Result<(), String> {
    let guard = slot.0.lock().await;
    match guard.as_ref() {
        Some(handle) => handle.send_ctrl_alt_del(),
        None => Err("not connected".into()),
    }
}

#[tauri::command]
async fn request_elevation_from_host(slot: State<'_, ClientSlot>) -> Result<(), String> {
    let guard = slot.0.lock().await;
    match guard.as_ref() {
        Some(handle) => handle.request_elevation(),
        None => Err("not connected".into()),
    }
}

#[tauri::command]
async fn set_stream_quality(slot: State<'_, ClientSlot>, fps: u8, quality: u8) -> Result<(), String> {
    let guard = slot.0.lock().await;
    match guard.as_ref() {
        Some(handle) => handle.set_quality(fps, quality),
        None => Err("not connected".into()),
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tracing_subscriber::fmt::init();

    tauri::Builder::default()
        .plugin(mobile::init_plugin())
        .manage(HostState::new())
        .manage(PendingApprovals::default())
        .manage(KickSignals::default())
        .manage(InjectorSlot(std::sync::OnceLock::new()))
        .manage(ClientSlot(Mutex::new(None)))
        .manage(StartupArgsSlot(Mutex::new(parse_startup_args())))
        .invoke_handler(tauri::generate_handler![
            start_hosting,
            stop_hosting,
            get_session_info,
            list_clients,
            set_allow_elevation,
            set_require_approval,
            respond_to_connection,
            disconnect_client,
            connect_to_remote,
            disconnect_from_host,
            send_input_event,
            send_ctrl_alt_del_signal,
            request_elevation_from_host,
            set_stream_quality,
            take_startup_connect_args,
            mobile::submit_mobile_frame,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
