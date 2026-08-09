use rand::Rng;
use serde::Serialize;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tokio::sync::{broadcast, Mutex, RwLock};
use uuid::Uuid;

/// The host's connection identity for the current run of the app.
/// Regenerated every time hosting starts (like TeamViewer's session-scoped
/// passcodes) rather than being a fixed, reusable credential.
#[derive(Clone, Serialize)]
pub struct SessionInfo {
    pub connection_id: String,
    pub passcode: String,
}

#[derive(Clone, Serialize, PartialEq)]
pub enum ClientStatus {
    PendingApproval,
    Connected,
}

#[derive(Clone, Serialize)]
pub struct ConnectedClient {
    pub id: String,
    pub address: String,
    pub connected_at: String,
    pub status: ClientStatus,
}

pub fn generate_session() -> SessionInfo {
    let mut rng = rand::thread_rng();
    let connection_id: String = (0..9).map(|_| rng.gen_range(0..10).to_string()).collect();
    let passcode: String = (0..6).map(|_| rng.gen_range(0..10).to_string()).collect();
    SessionInfo {
        connection_id,
        passcode,
    }
}

pub type ClientMap = Arc<Mutex<HashMap<Uuid, ConnectedClient>>>;

/// Shared state for the host role. One `HostState` lives for the lifetime of
/// a hosting session; frontend commands and the network layer both read/
/// write through the `Arc`.
#[derive(Clone)]
pub struct HostState {
    pub session: Arc<RwLock<Option<SessionInfo>>>,
    pub clients: ClientMap,
    /// Mirrors the "Allow Control Elevation" toggle in the dashboard.
    pub allow_elevation: Arc<AtomicBool>,
    /// Mirrors "require manual approval for new connections". On by default;
    /// a correct passcode alone will not admit a client while this is true.
    pub require_connection_approval: Arc<AtomicBool>,
    /// Broadcasts JPEG frame bytes from the capture loop to every connected
    /// client-handler task.
    pub frame_tx: broadcast::Sender<Arc<Vec<u8>>>,
    /// Current capture quality (1-100 JPEG quality) and target FPS, shared
    /// so the capture loop can react to `set_quality` commands.
    pub quality: Arc<RwLock<QualitySettings>>,
    pub capture_active: Arc<AtomicBool>,
    /// Set once when hosting starts, by whichever capture path is active
    /// (xcap on desktop, the Kotlin/MediaProjection bridge on Android), so
    /// network.rs can read it per-connection/per-input-event without
    /// re-querying the OS (and without needing to know which platform API
    /// produced it).
    pub screen_size: Arc<RwLock<(i32, i32)>>,
}

#[derive(Clone, Copy, Serialize)]
pub struct QualitySettings {
    pub fps: u8,
    pub jpeg_quality: u8,
}

impl Default for QualitySettings {
    fn default() -> Self {
        Self {
            fps: 15,
            jpeg_quality: 60,
        }
    }
}

impl HostState {
    pub fn new() -> Self {
        let (frame_tx, _rx) = broadcast::channel(4);
        Self {
            session: Arc::new(RwLock::new(None)),
            clients: Arc::new(Mutex::new(HashMap::new())),
            allow_elevation: Arc::new(AtomicBool::new(false)),
            require_connection_approval: Arc::new(AtomicBool::new(true)),
            frame_tx,
            quality: Arc::new(RwLock::new(QualitySettings::default())),
            capture_active: Arc::new(AtomicBool::new(false)),
            screen_size: Arc::new(RwLock::new((1920, 1080))),
        }
    }
}

impl Default for HostState {
    fn default() -> Self {
        Self::new()
    }
}

/// Constant-time-ish comparison to avoid trivial timing side channels on
/// passcode checks. Not a substitute for rate limiting (see network.rs),
/// which is the real defense against brute force.
pub fn passcode_matches(expected: &str, provided: &str) -> bool {
    if expected.len() != provided.len() {
        return false;
    }
    expected
        .bytes()
        .zip(provided.bytes())
        .fold(0u8, |acc, (a, b)| acc | (a ^ b))
        == 0
}
