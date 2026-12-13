use std::thread;
use std::time::Duration;

use tauri::Manager;

fn start_backend() {
    // Start the local HTTP server (serves UI + API) on a fixed port.
    thread::spawn(|| {
        corner_app::run_server(8765);
    });
    // Give the server a moment to bind.
    thread::sleep(Duration::from_millis(300));
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .setup(|app| {
            // Android no tiene /tmp: usa la caché de la app para las sesiones
            // del exportador (y para desktop, su carpeta de caché).
            if let Ok(dir) = app.path().app_cache_dir() {
                let _ = std::fs::create_dir_all(&dir);
                std::env::set_var("JARRET_WORK_DIR", dir);
            }
            start_backend();
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running Jarret Corner Tools");
}
