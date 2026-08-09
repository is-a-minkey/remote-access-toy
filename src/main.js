import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

// ---------------------------------------------------------------------
// Mode switch
// ---------------------------------------------------------------------
const tabs = document.querySelectorAll(".tab");
const views = { host: document.getElementById("view-host"), client: document.getElementById("view-client") };

tabs.forEach((tab) => {
  tab.addEventListener("click", () => {
    tabs.forEach((t) => t.classList.remove("active"));
    tab.classList.add("active");
    Object.values(views).forEach((v) => v.classList.remove("active"));
    views[tab.dataset.mode].classList.add("active");
  });
});

// ---------------------------------------------------------------------
// Host view
// ---------------------------------------------------------------------
const hostIdEl = document.getElementById("host-id");
const hostPasscodeEl = document.getElementById("host-passcode");
const hostStatusDot = document.getElementById("host-status-dot");
const hostStatusText = document.getElementById("host-status-text");
const toggleHostBtn = document.getElementById("btn-toggle-host");
const toggleElevation = document.getElementById("toggle-elevation");
const toggleApproval = document.getElementById("toggle-approval");
const clientListEl = document.getElementById("client-list");

let hosting = false;

toggleHostBtn.addEventListener("click", async () => {
  if (!hosting) {
    toggleHostBtn.disabled = true;
    try {
      const session = await invoke("start_hosting");
      hostIdEl.textContent = formatGroups(session.connection_id, 3);
      hostPasscodeEl.textContent = formatGroups(session.passcode, 3);
      hosting = true;
      hostStatusDot.classList.add("live");
      hostStatusText.textContent = "Hosting — waiting for connections";
      toggleHostBtn.textContent = "Stop hosting";
      toggleHostBtn.classList.add("stop");
    } catch (err) {
      hostStatusText.textContent = `Failed to start: ${err}`;
    } finally {
      toggleHostBtn.disabled = false;
    }
  } else {
    await invoke("stop_hosting");
    hosting = false;
    hostIdEl.textContent = "— — — — — — — — —";
    hostPasscodeEl.textContent = "— — — — — —";
    hostStatusDot.classList.remove("live");
    hostStatusText.textContent = "Not hosting";
    toggleHostBtn.textContent = "Start hosting";
    toggleHostBtn.classList.remove("stop");
    renderClients([]);
  }
});

toggleElevation.addEventListener("change", () => {
  invoke("set_allow_elevation", { allow: toggleElevation.checked });
});

toggleApproval.addEventListener("change", () => {
  invoke("set_require_approval", { require: toggleApproval.checked });
});

function formatGroups(str, size) {
  return str.match(new RegExp(`.{1,${size}}`, "g")).join(" ");
}

function renderClients(clients) {
  clientListEl.innerHTML = "";
  if (clients.length === 0) {
    clientListEl.innerHTML = '<li class="empty">No one is connected</li>';
    return;
  }
  for (const c of clients) {
    const li = document.createElement("li");
    li.innerHTML = `
      <span class="client-address">${c.address}</span>
      <button class="disconnect-btn" data-id="${c.id}">Disconnect</button>
    `;
    li.querySelector(".disconnect-btn").addEventListener("click", (e) => {
      invoke("disconnect_client", { clientId: e.target.dataset.id });
    });
    clientListEl.appendChild(li);
  }
}

async function refreshClients() {
  if (!hosting) return;
  renderClients(await invoke("list_clients"));
}

listen("client-connected", refreshClients);
listen("client-disconnected", refreshClients);

// Incoming-connection approval banner (only shown while "require approval" is on).
listen("incoming-connection", (event) => {
  const { id, address } = event.payload;
  const banner = document.createElement("div");
  banner.className = "approval-banner";
  banner.innerHTML = `
    <span>Connection request from <span class="mono">${address}</span></span>
    <span>
      <button class="accept">Accept</button>
      <button class="reject">Reject</button>
    </span>
  `;
  banner.querySelector(".accept").addEventListener("click", () => {
    invoke("respond_to_connection", { clientId: id, accept: true });
    banner.remove();
  });
  banner.querySelector(".reject").addEventListener("click", () => {
    invoke("respond_to_connection", { clientId: id, accept: false });
    banner.remove();
  });
  document.querySelector(".clients").prepend(banner);
});

listen("elevation-requested", () => {
  hostStatusText.textContent = "Remote client requested elevated access…";
});

// ---------------------------------------------------------------------
// Client view
// ---------------------------------------------------------------------
const addressInput = document.getElementById("input-address");
const passcodeInput = document.getElementById("input-passcode");
const connectBtn = document.getElementById("btn-connect");
const connectStatus = document.getElementById("client-connect-status");
const connectForm = document.getElementById("client-connect");
const sessionView = document.getElementById("client-session");
const canvas = document.getElementById("remote-canvas");
const ctx = canvas.getContext("2d");
const overlay = document.getElementById("client-overlay");
const cadBtn = document.getElementById("btn-cad");
const elevateBtn = document.getElementById("btn-elevate");
const disconnectBtn = document.getElementById("btn-disconnect");
const qualitySelect = document.getElementById("select-quality");

const QUALITY_PRESETS = {
  low: { fps: 10, quality: 40 },
  balanced: { fps: 15, quality: 60 },
  high: { fps: 24, quality: 80 },
};

connectBtn.addEventListener("click", async () => {
  const address = addressInput.value.trim();
  const passcode = passcodeInput.value.trim();
  if (!address || !passcode) {
    connectStatus.textContent = "Enter both an address and a passcode.";
    connectStatus.classList.add("error");
    return;
  }
  connectBtn.disabled = true;
  connectStatus.classList.remove("error");
  connectStatus.textContent = "Connecting…";
  try {
    await invoke("connect_to_remote", { address, passcode });
  } catch (err) {
    connectStatus.textContent = String(err);
    connectStatus.classList.add("error");
    connectBtn.disabled = false;
  }
});

// --- Launch with `--connect <address> --passcode <passcode>` (e.g. from a
// .bat shortcut) to skip typing the form in by hand. This calls the exact
// same connect_to_remote command the button above does -- it's a data-entry
// shortcut, not a different code path, so every host-side gate (passcode
// check, the approval banner, the visible session indicator) still applies
// exactly as if this had been typed in manually.
(async () => {
  const startupArgs = await invoke("take_startup_connect_args");
  if (!startupArgs) return;

  tabs.forEach((t) => t.classList.remove("active"));
  document.getElementById("tab-client").classList.add("active");
  views.host.classList.remove("active");
  views.client.classList.add("active");

  addressInput.value = startupArgs.address;
  passcodeInput.value = startupArgs.passcode;
  connectStatus.textContent = "Connecting via startup shortcut…";
  connectBtn.disabled = true;
  try {
    await invoke("connect_to_remote", { address: startupArgs.address, passcode: startupArgs.passcode });
  } catch (err) {
    connectStatus.textContent = String(err);
    connectStatus.classList.add("error");
    connectBtn.disabled = false;
  }
})();

// --- .bat generator: fills in the form's current values, doesn't call out
// anywhere or touch the clipboard API (no extra Tauri plugin/permission
// needed for that) -- just reveals a selectable, pre-selected textarea.
const genBatBtn = document.getElementById("btn-gen-bat");
const batOutput = document.getElementById("bat-output");
genBatBtn.addEventListener("click", () => {
  const address = addressInput.value.trim();
  const passcode = passcodeInput.value.trim();
  if (!address || !passcode) {
    connectStatus.textContent = "Enter both an address and a passcode first.";
    connectStatus.classList.add("error");
    return;
  }
  batOutput.value =
    `@echo off\r\n` +
    `REM Double-click to launch and connect. Edit the .exe path below if you\r\n` +
    `REM move this file away from the installed app.\r\n` +
    `"%~dp0RemoteAccess.exe" --connect "${address}" --passcode "${passcode}"\r\n`;
  batOutput.classList.remove("hidden");
  batOutput.focus();
  batOutput.select();
});

listen("awaiting-host-approval", () => {
  connectStatus.textContent = "Waiting for the host to accept the connection…";
});

listen("host-rejected", (event) => {
  connectStatus.textContent = `Connection refused: ${event.payload}`;
  connectStatus.classList.add("error");
  connectBtn.disabled = false;
});

listen("connected-to-host", (event) => {
  connectForm.classList.add("hidden");
  sessionView.classList.remove("hidden");
  const { screen_w, screen_h } = event.payload;
  canvas.width = screen_w || 1920;
  canvas.height = screen_h || 1080;
  applyQuality();
});

listen("disconnected-from-host", () => {
  sessionView.classList.add("hidden");
  connectForm.classList.remove("hidden");
  connectBtn.disabled = false;
  connectStatus.textContent = "Disconnected.";
});

listen("frame", (event) => {
  const img = new Image();
  img.onload = () => {
    ctx.drawImage(img, 0, 0, canvas.width, canvas.height);
  };
  img.src = `data:image/jpeg;base64,${event.payload}`;
});

listen("elevation-result", (event) => {
  const { message } = event.payload;
  overlay.textContent = message;
  overlay.classList.remove("hidden");
  setTimeout(() => overlay.classList.add("hidden"), 3000);
});

qualitySelect.addEventListener("change", applyQuality);
function applyQuality() {
  const preset = QUALITY_PRESETS[qualitySelect.value];
  invoke("set_stream_quality", { fps: preset.fps, quality: preset.quality });
}

cadBtn.addEventListener("click", () => invoke("send_ctrl_alt_del_signal"));
elevateBtn.addEventListener("click", () => invoke("request_elevation_from_host"));
disconnectBtn.addEventListener("click", async () => {
  await invoke("disconnect_from_host");
  sessionView.classList.add("hidden");
  connectForm.classList.remove("hidden");
  connectBtn.disabled = false;
});

// --- Input capture: mouse + keyboard on the canvas, forwarded to the host. ---
canvas.addEventListener("mousemove", (e) => {
  const rect = canvas.getBoundingClientRect();
  const x = (e.clientX - rect.left) / rect.width;
  const y = (e.clientY - rect.top) / rect.height;
  invoke("send_input_event", { event: { kind: "mouse_move", x, y } });
});

canvas.addEventListener("mousedown", (e) => {
  invoke("send_input_event", {
    event: { kind: "mouse_button", button: buttonName(e.button), pressed: true },
  });
});

canvas.addEventListener("mouseup", (e) => {
  invoke("send_input_event", {
    event: { kind: "mouse_button", button: buttonName(e.button), pressed: false },
  });
});

canvas.addEventListener(
  "wheel",
  (e) => {
    e.preventDefault();
    invoke("send_input_event", {
      event: { kind: "mouse_scroll", dx: Math.sign(e.deltaX) * -1, dy: Math.sign(e.deltaY) * -1 },
    });
  },
  { passive: false }
);

canvas.setAttribute("tabindex", "0");
canvas.addEventListener("keydown", (e) => {
  e.preventDefault();
  invoke("send_input_event", { event: { kind: "key", key: e.key, pressed: true } });
});
canvas.addEventListener("keyup", (e) => {
  e.preventDefault();
  invoke("send_input_event", { event: { kind: "key", key: e.key, pressed: false } });
});

function buttonName(code) {
  return code === 2 ? "right" : code === 1 ? "middle" : "left";
}

// --- Touch input: lets a touchscreen (Android, iPadOS Safari, etc.) client
// control a remote host through the same send_input_event pipeline mouse
// events use. One finger drags the pointer and taps click; there's no
// gesture vocabulary for right-click/scroll here deliberately -- add a
// two-finger-scroll / long-press-for-right-click layer on top of this if
// you want it, this is the minimal mapping that makes the viewer usable
// on a phone or tablet.
let touchActive = false;

canvas.addEventListener(
  "touchstart",
  (e) => {
    e.preventDefault();
    const touch = e.touches[0];
    if (!touch) return;
    touchActive = true;
    sendTouchAsMouse(touch, "mouse_move");
    invoke("send_input_event", {
      event: { kind: "mouse_button", button: "left", pressed: true },
    });
  },
  { passive: false }
);

canvas.addEventListener(
  "touchmove",
  (e) => {
    e.preventDefault();
    const touch = e.touches[0];
    if (!touch || !touchActive) return;
    sendTouchAsMouse(touch, "mouse_move");
  },
  { passive: false }
);

canvas.addEventListener(
  "touchend",
  (e) => {
    e.preventDefault();
    if (!touchActive) return;
    touchActive = false;
    invoke("send_input_event", {
      event: { kind: "mouse_button", button: "left", pressed: false },
    });
  },
  { passive: false }
);

function sendTouchAsMouse(touch, kind) {
  const rect = canvas.getBoundingClientRect();
  const x = (touch.clientX - rect.left) / rect.width;
  const y = (touch.clientY - rect.top) / rect.height;
  invoke("send_input_event", { event: { kind, x, y } });
}

// --- Android host role: MediaProjection frames arrive as "mobile-frame"
// events from the Kotlin plugin (base64 JPEG), not as WebSocket frames the
// way a remote client's video does -- forward each one into the same
// broadcast pipeline capture.rs feeds on desktop. Harmless no-op on
// desktop builds since the event is never emitted there.
listen("mobile-frame", (event) => {
  invoke("submit_mobile_frame", { jpegBase64: event.payload.data });
});
