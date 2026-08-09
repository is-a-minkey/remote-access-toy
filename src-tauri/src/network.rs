use crate::elevation;
use crate::input::{InputEvent, InputInjector};
use crate::session::{passcode_matches, ClientStatus, ConnectedClient, HostState};
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use tauri::{AppHandle, Emitter};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::oneshot;
use tokio_tungstenite::tungstenite::Message;
use uuid::Uuid;

const MAX_AUTH_ATTEMPTS_PER_CONN: u8 = 3;

#[derive(Deserialize)]
#[serde(tag = "type")]
enum ClientToHost {
    #[serde(rename = "auth")]
    Auth { passcode: String },
    #[serde(rename = "input")]
    Input(InputEvent),
    #[serde(rename = "ctrl_alt_del")]
    CtrlAltDel,
    #[serde(rename = "elevation_request")]
    ElevationRequest,
    #[serde(rename = "set_quality")]
    SetQuality { fps: u8, quality: u8 },
}

#[derive(Serialize)]
#[serde(tag = "type")]
enum HostToClient<'a> {
    #[serde(rename = "auth_result")]
    AuthResult { success: bool, reason: &'a str },
    #[serde(rename = "pending_approval")]
    PendingApproval,
    #[serde(rename = "connect_accepted")]
    ConnectAccepted { screen_w: i32, screen_h: i32 },
    #[serde(rename = "connect_rejected")]
    ConnectRejected,
    #[serde(rename = "elevation_result")]
    ElevationResult { granted: bool, message: String },
}

/// Pending host-side approvals, keyed by client id, resolved when the host
/// user clicks Accept/Reject in the dashboard (see `respond_to_connection`
/// Tauri command in main.rs).
pub type PendingApprovals = Arc<tokio::sync::Mutex<std::collections::HashMap<Uuid, oneshot::Sender<bool>>>>;

/// One-shot "please disconnect" signal per active client, used by the
/// dashboard's one-click disconnect button.
pub type KickSignals = Arc<tokio::sync::Mutex<std::collections::HashMap<Uuid, oneshot::Sender<()>>>>;

#[derive(Clone)]
pub struct NetworkState {
    pub host: HostState,
    pub app: AppHandle,
    pub pending: PendingApprovals,
    pub kicks: KickSignals,
    pub injector: Arc<InputInjector>,
}

/// Called by the `disconnect_client` Tauri command. Firing the stored
/// sender wakes the matching connection's `tokio::select!` (see
/// `handle_connection`), which then closes the socket and cleans up.
pub async fn disconnect_client(state: &NetworkState, id: Uuid) {
    if let Some(tx) = state.kicks.lock().await.remove(&id) {
        let _ = tx.send(());
    }
}

pub async fn start_host_server(state: NetworkState, port: u16) -> Result<(), String> {
    let listener = TcpListener::bind(("0.0.0.0", port))
        .await
        .map_err(|e| format!("bind failed: {e}"))?;

    tracing::info!("host listening on port {port}");

    loop {
        let (stream, addr) = match listener.accept().await {
            Ok(pair) => pair,
            Err(e) => {
                tracing::warn!("accept failed: {e}");
                continue;
            }
        };
        let state = state.clone();
        tokio::spawn(async move {
            if let Err(e) = handle_connection(stream, addr.to_string(), state).await {
                tracing::info!("connection closed: {e}");
            }
        });
    }
}

async fn handle_connection(
    stream: TcpStream,
    address: String,
    state: NetworkState,
) -> Result<(), String> {
    let ws = tokio_tungstenite::accept_async(stream)
        .await
        .map_err(|e| e.to_string())?;
    let (mut write, mut read) = ws.split();
    let client_id = Uuid::new_v4();

    // --- Auth phase: require a correct passcode, with a small attempt cap
    // so a connection can't be held open for unlimited brute-force guesses.
    let mut attempts = 0u8;
    loop {
        let Some(Ok(Message::Text(txt))) = read.next().await else {
            return Err("connection closed during auth".into());
        };
        let Ok(ClientToHost::Auth { passcode }) = serde_json::from_str(&txt) else {
            continue;
        };
        let expected = {
            let session = state.host.session.read().await;
            session.as_ref().map(|s| s.passcode.clone())
        };
        let Some(expected) = expected else {
            send_json(&mut write, &HostToClient::AuthResult { success: false, reason: "hosting not active" }).await?;
            return Err("hosting not active".into());
        };

        if passcode_matches(&expected, &passcode) {
            break;
        }
        attempts += 1;
        let reason = if attempts >= MAX_AUTH_ATTEMPTS_PER_CONN {
            send_json(&mut write, &HostToClient::AuthResult { success: false, reason: "too many attempts" }).await?;
            return Err("too many failed auth attempts".into());
        } else {
            "incorrect passcode"
        };
        send_json(&mut write, &HostToClient::AuthResult { success: false, reason }).await?;
    }

    // --- Approval phase: even with a correct passcode, require the host
    // user to accept the incoming session unless they've turned that off.
    if state.host.require_connection_approval.load(Ordering::Relaxed) {
        send_json(&mut write, &HostToClient::PendingApproval).await?;

        let (tx, rx) = oneshot::channel();
        state.pending.lock().await.insert(client_id, tx);
        let _ = state.app.emit(
            "incoming-connection",
            serde_json::json!({ "id": client_id.to_string(), "address": address }),
        );

        let approved = rx.await.unwrap_or(false);
        if !approved {
            send_json(&mut write, &HostToClient::ConnectRejected).await?;
            return Ok(());
        }
    }

    send_json(&mut write, &HostToClient::AuthResult { success: true, reason: "" }).await?;

    let (screen_w, screen_h) = *state.host.screen_size.read().await;
    send_json(
        &mut write,
        &HostToClient::ConnectAccepted { screen_w, screen_h },
    )
    .await?;

    register_client(&state, client_id, &address).await;
    let _ = state.app.emit("client-connected", client_snapshot(&state).await);

    // --- Active session: forward frames out, handle input/control in,
    // and stay ready to be kicked by the host's disconnect button. ---
    let mut frame_rx = state.host.frame_tx.subscribe();
    let mut write = write;

    let (kick_tx, mut kick_rx) = oneshot::channel::<()>();
    state.kicks.lock().await.insert(client_id, kick_tx);

    let outgoing = async {
        loop {
            match frame_rx.recv().await {
                Ok(frame) => {
                    if write.send(Message::Binary((*frame).clone())).await.is_err() {
                        break;
                    }
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(_) => break,
            }
        }
    };

    let incoming = async {
        while let Some(Ok(msg)) = read.next().await {
            let Message::Text(txt) = msg else { continue };
            let Ok(cmd) = serde_json::from_str::<ClientToHost>(&txt) else {
                continue;
            };
            handle_client_command(&state, client_id, cmd).await;
        }
    };

    tokio::select! {
        _ = outgoing => {}
        _ = incoming => {}
        _ = &mut kick_rx => { tracing::info!("client {client_id} disconnected by host"); }
    }

    state.kicks.lock().await.remove(&client_id);
    unregister_client(&state, client_id).await;
    let _ = state.app.emit("client-disconnected", client_snapshot(&state).await);
    Ok(())
}

async fn handle_client_command(state: &NetworkState, client_id: Uuid, cmd: ClientToHost) {
    match cmd {
        ClientToHost::Input(event) => {
            let (w, h) = *state.host.screen_size.read().await;
            if let Err(e) = state.injector.apply(&event, w, h) {
                tracing::warn!("input injection failed: {e}");
            }
        }
        ClientToHost::CtrlAltDel => {
            if let Err(e) = crate::input::send_ctrl_alt_del() {
                tracing::warn!("ctrl+alt+del failed: {e}");
            }
        }
        ClientToHost::ElevationRequest => {
            if !state.host.allow_elevation.load(Ordering::Relaxed) {
                let _ = state.app.emit(
                    "elevation-result",
                    serde_json::json!({ "clientId": client_id, "granted": false, "message": "Elevation is disabled by host" }),
                );
                return;
            }
            let _ = state.app.emit("elevation-requested", serde_json::json!({ "clientId": client_id }));
            let result = elevation::request_os_elevation().await;
            let _ = state.app.emit(
                "elevation-result",
                serde_json::json!({ "clientId": client_id, "granted": result.granted, "message": result.message }),
            );
        }
        ClientToHost::SetQuality { fps, quality } => {
            let mut q = state.host.quality.write().await;
            q.fps = fps.clamp(1, 30);
            q.jpeg_quality = quality.clamp(10, 95);
        }
        ClientToHost::Auth { .. } => { /* only valid during the auth phase */ }
    }
}

async fn register_client(state: &NetworkState, id: Uuid, address: &str) {
    state.host.clients.lock().await.insert(
        id,
        ConnectedClient {
            id: id.to_string(),
            address: address.to_string(),
            connected_at: chrono_now(),
            status: ClientStatus::Connected,
        },
    );
    state.host.capture_active.store(true, Ordering::Relaxed);
}

async fn unregister_client(state: &NetworkState, id: Uuid) {
    let mut clients = state.host.clients.lock().await;
    clients.remove(&id);
    if clients.is_empty() {
        state.host.capture_active.store(false, Ordering::Relaxed);
    }
}

async fn client_snapshot(state: &NetworkState) -> Vec<ConnectedClient> {
    state.host.clients.lock().await.values().cloned().collect()
}

async fn send_json<S>(
    write: &mut futures_util::stream::SplitSink<
        tokio_tungstenite::WebSocketStream<S>,
        Message,
    >,
    value: &impl Serialize,
) -> Result<(), String>
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    let txt = serde_json::to_string(value).map_err(|e| e.to_string())?;
    write.send(Message::Text(txt)).await.map_err(|e| e.to_string())
}

fn chrono_now() -> String {
    // Avoids pulling in the `chrono` crate for one timestamp; RFC 3339-ish
    // via std is enough for a "connected at" display string.
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    format!("{}", now.as_secs())
}

// ---------------------------------------------------------------------
// Client role: connect out to a host and view its stream.
// ---------------------------------------------------------------------

/// Handle to an active outbound connection. Held in Tauri-managed state so
/// that separate commands (send_input, request_elevation, set_quality,
/// send_ctrl_alt_del_signal) can push onto the same socket that
/// `connect_to_host` opened, without fighting over the split sink directly.
#[derive(Clone)]
pub struct ClientHandle {
    outbound: tokio::sync::mpsc::UnboundedSender<Message>,
}

impl ClientHandle {
    fn send_value(&self, value: &impl Serialize) -> Result<(), String> {
        let txt = serde_json::to_string(value).map_err(|e| e.to_string())?;
        self.outbound
            .send(Message::Text(txt))
            .map_err(|_| "connection closed".to_string())
    }

    pub fn send_input(&self, event: InputEvent) -> Result<(), String> {
        // `InputEvent` is itself internally tagged (`kind`); merge in a
        // `type: "input"` field alongside it rather than nesting tagged
        // enums, so the host's flat `{"type":"input","kind":"mouse_move",...}`
        // parser (see ClientToHost) sees exactly the shape it expects.
        let mut value = serde_json::to_value(&event).map_err(|e| e.to_string())?;
        if let serde_json::Value::Object(ref mut map) = value {
            map.insert("type".into(), serde_json::Value::String("input".into()));
        }
        self.outbound
            .send(Message::Text(value.to_string()))
            .map_err(|_| "connection closed".to_string())
    }

    pub fn send_ctrl_alt_del(&self) -> Result<(), String> {
        self.send_value(&serde_json::json!({ "type": "ctrl_alt_del" }))
    }

    pub fn request_elevation(&self) -> Result<(), String> {
        self.send_value(&serde_json::json!({ "type": "elevation_request" }))
    }

    pub fn set_quality(&self, fps: u8, quality: u8) -> Result<(), String> {
        self.send_value(&serde_json::json!({ "type": "set_quality", "fps": fps, "quality": quality }))
    }
}

pub async fn connect_to_host(
    app: AppHandle,
    host_addr: String,
    passcode: String,
) -> Result<ClientHandle, String> {
    let url = format!("ws://{host_addr}");
    let (ws_stream, _) = tokio_tungstenite::connect_async(&url)
        .await
        .map_err(|e| format!("could not reach host: {e}"))?;
    let (mut write, mut read) = ws_stream.split();

    send_json(&mut write, &ClientAuth { r#type: "auth", passcode }).await?;

    // Handshake: block until the host accepts, rejects, or the passcode is
    // wrong. Only once accepted do we hand control to the long-running
    // reader/writer tasks below.
    loop {
        let Some(Ok(msg)) = read.next().await else {
            return Err("connection closed".into());
        };
        match msg {
            Message::Text(txt) => {
                let Ok(v) = serde_json::from_str::<serde_json::Value>(&txt) else { continue };
                match v.get("type").and_then(|t| t.as_str()) {
                    Some("auth_result") if v["success"] == true => continue,
                    Some("auth_result") => {
                        let reason = v["reason"].as_str().unwrap_or("rejected").to_string();
                        let _ = app.emit("host-rejected", &reason);
                        return Err(reason);
                    }
                    Some("pending_approval") => {
                        let _ = app.emit("awaiting-host-approval", ());
                    }
                    Some("connect_rejected") => {
                        let _ = app.emit("host-rejected", "Host declined the connection");
                        return Err("Host declined the connection".into());
                    }
                    Some("connect_accepted") => {
                        let _ = app.emit("connected-to-host", &v);
                        break;
                    }
                    _ => {}
                }
            }
            Message::Close(_) => return Err("host closed connection".into()),
            _ => {}
        }
    }

    let (outbound_tx, mut outbound_rx) = tokio::sync::mpsc::unbounded_channel::<Message>();

    // Writer task: forwards anything commands push onto `outbound_tx` to
    // the socket. Owns `write` for the rest of the connection's life.
    tokio::spawn(async move {
        while let Some(msg) = outbound_rx.recv().await {
            if write.send(msg).await.is_err() {
                break;
            }
        }
    });

    // Reader task: frames -> `frame` events (base64, for simplicity -- see
    // note below), control messages -> their own named events.
    let app_reader = app.clone();
    tokio::spawn(async move {
        while let Some(Ok(msg)) = read.next().await {
            match msg {
                Message::Binary(bytes) => {
                    use base64::Engine;
                    let encoded = base64::engine::general_purpose::STANDARD.encode(&bytes);
                    let _ = app_reader.emit("frame", encoded);
                }
                Message::Text(txt) => {
                    if let Ok(v) = serde_json::from_str::<serde_json::Value>(&txt) {
                        if v.get("type").and_then(|t| t.as_str()) == Some("elevation_result") {
                            let _ = app_reader.emit("elevation-result", &v);
                        }
                    }
                }
                Message::Close(_) => break,
                _ => {}
            }
        }
        let _ = app_reader.emit("disconnected-from-host", ());
    });

    Ok(ClientHandle { outbound: outbound_tx })
}

#[derive(Serialize)]
struct ClientAuth {
    r#type: &'static str,
    passcode: String,
}
