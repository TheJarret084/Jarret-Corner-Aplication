use std::thread;
use std::time::Duration;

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
    start_backend();

    tauri::Builder::default()
        .run(tauri::generate_context!())
        .expect("error while running Jarret Corner Tools");
}
