fn main() {
    // Only these commands exist for the window; anything else is rejected by Tauri itself.
    let commands = tauri_build::AppManifest::new().commands(&[
        "view",
        "adapters",
        "start",
        "stop",
        "suggest",
        "new_qr",
        "answer",
        "disconnect",
        "pick_files",
        "pick_folder",
        "paste_image",
        "queue_remove",
        "send",
        "send_text",
        "accept",
        "reject",
        "cancel",
        "pause",
        "clear_finished",
        "info",
        "set_settings",
        "set_autostart",
        "set_send_to",
        "pick_receive_dir",
        "pick_pem",
        "history",
        "clear_history",
        "open_receive_dir",
        "export_diagnostics",
        "close_choice",
    ]);
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(commands))
        .expect("tauri build script");
}
