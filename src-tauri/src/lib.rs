mod commands;
mod connections;

#[allow(clippy::expect_used)] // nothing sensible to do if the window system fails to start
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(commands::AppState::default())
        .on_window_event(commands::on_window_event)
        .invoke_handler(tauri::generate_handler![
            commands::list_connections,
            commands::save_connection,
            commands::update_connection,
            commands::delete_connection,
            commands::connect,
            commands::disconnect,
            commands::list,
            commands::upload_files,
            commands::download,
            commands::remove,
            commands::make_dir,
        ])
        .run(tauri::generate_context!())
        .expect("error while running RubberDuck");
}
