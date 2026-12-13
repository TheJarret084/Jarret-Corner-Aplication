use std::thread;
use std::time::Duration;

use tauri::Manager;
use tauri_plugin_opener::OpenerExt;

fn start_backend() {
    // Start the local HTTP server (serves UI + API) on a fixed port.
    thread::spawn(|| {
        corner_app::run_server(8765);
    });
    // Give the server a moment to bind.
    thread::sleep(Duration::from_millis(300));
}

/// Abre una URL en el navegador del sistema. En Android las descargas `blob:`
/// no funcionan dentro del WebView, así que servimos el resultado por HTTP y
/// dejamos que el navegador lo guarde en Descargas.
#[tauri::command]
fn open_external(app: tauri::AppHandle, url: String) -> Result<(), String> {
    app.opener()
        .open_url(url, None::<&str>)
        .map_err(|e| e.to_string())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .invoke_handler(tauri::generate_handler![open_external])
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
