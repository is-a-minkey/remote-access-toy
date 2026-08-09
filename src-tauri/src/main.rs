// Thin desktop entry point. Mobile targets don't use this file at all --
// they compile src-tauri as a library (see [lib] in Cargo.toml) and call
// remote_access_app_lib::run() through the mobile_entry_point macro in
// lib.rs instead. Keep this file minimal; put real logic in lib.rs.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    remote_access_app_lib::run();
}
