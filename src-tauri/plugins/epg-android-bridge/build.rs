const COMMANDS: &[&str] = &[
    "ping",
    "saf_save_text_file",
    "saf_read_text_file",
    "share_text_file",
    "saf_save_binary_file",
    "saf_read_binary_file",
    "share_binary_file",
    "configure_system_bars",
    "move_task_to_back",
    "set_sync_wake_lock",
];

fn main() {
    tauri_plugin::Builder::new(COMMANDS)
        .android_path("android")
        .build();
}
