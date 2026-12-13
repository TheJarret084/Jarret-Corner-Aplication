use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::io::{Cursor, Read};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tiny_http::{Header, Method, Response, Server, StatusCode};

static INDEX_HTML: &str = include_str!("../static/index.html");
static STYLE_CSS: &str = include_str!("../static/style.css");
static APP_JS: &str = include_str!("../static/app.js");

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

#[derive(Serialize)]
struct InfoResponse {
    app: corner_core::AppInfo,
    projects: Vec<corner_core::ProjectInfo>,
}

#[derive(Serialize)]
struct ErrorResponse {
    error: String,
}

/* ------------------------------------------------------------------ */
/* Jobs                                                                */
/* ------------------------------------------------------------------ */

struct JobState {
    percent: u8,
    stage: String,
    done: bool,
    error: Option<String>,
    result: Option<Vec<u8>>,
    out_name: String,
    out_kind: String,
    created: Instant,
}

struct JobStore {
    inner: Mutex<HashMap<String, Arc<Mutex<JobState>>>>,
}

fn jobs() -> &'static JobStore {
    static JOBS: OnceLock<JobStore> = OnceLock::new();
    JOBS.get_or_init(|| JobStore { inner: Mutex::new(HashMap::new()) })
}

fn new_id(prefix: &str) -> String {
    let n = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let t = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    format!("{prefix}{t:x}{n:x}")
}

fn new_job(out_name: String, out_kind: String) -> (String, Arc<Mutex<JobState>>) {
    let id = new_id("job");
    let state = Arc::new(Mutex::new(JobState {
        percent: 0,
        stage: "En cola".to_string(),
        done: false,
        error: None,
        result: None,
        out_name,
        out_kind,
        created: Instant::now(),
    }));
    {
        let mut map = jobs().inner.lock().unwrap();
        // Purga trabajos viejos para no crecer sin límite.
        map.retain(|_, j| {
            if let Ok(g) = j.try_lock() {
                g.created.elapsed() < Duration::from_secs(30 * 60)
            } else {
                true
            }
        });
        map.insert(id.clone(), state.clone());
    }
    (id, state)
}

fn reporter(state: Arc<Mutex<JobState>>) -> impl FnMut(u8, &str) {
    move |percent, stage| {
        if let Ok(mut g) = state.lock() {
            if percent >= g.percent {
                g.percent = percent;
            }
            g.stage = stage.to_string();
        }
    }
}

fn spawn_job<F>(state: Arc<Mutex<JobState>>, work: F)
where
    F: FnOnce(&mut dyn FnMut(u8, &str)) -> Result<Vec<u8>, String> + Send + 'static,
{
    std::thread::spawn(move || {
        let mut progress = reporter(state.clone());
        let result = work(&mut progress);
        let mut g = state.lock().unwrap();
        match result {
            Ok(bytes) => {
                g.percent = 100;
                g.stage = "Completado".to_string();
                g.done = true;
                g.result = Some(bytes);
            }
            Err(err) => {
                g.stage = "Error".to_string();
                g.error = Some(err);
                g.done = true;
            }
        }
    });
}

/* ------------------------------------------------------------------ */
/* Carpetas de trabajo y sesiones del Spritemap                        */
/* ------------------------------------------------------------------ */

fn probe_writable(dir: &Path) -> bool {
    if fs::create_dir_all(dir).is_err() {
        return false;
    }
    let probe = dir.join(".write_test");
    let ok = fs::write(&probe, b"ok").is_ok();
    let _ = fs::remove_file(&probe);
    ok
}

/// Carpeta base escribible. En Android `TMPDIR` puede no estar definido, así
/// que probamos la caché de la app y, por último, el temp_dir del sistema.
fn work_root() -> PathBuf {
    if let Ok(dir) = std::env::var("JARRET_WORK_DIR") {
        if !dir.trim().is_empty() {
            let path = PathBuf::from(dir);
            if probe_writable(&path) {
                return path;
            }
        }
    }
    let mut candidates: Vec<PathBuf> = Vec::new();
    for key in ["TMPDIR", "TMP", "TEMP"] {
        if let Ok(dir) = std::env::var(key) {
            if !dir.trim().is_empty() {
                candidates.push(PathBuf::from(dir).join("jarret-corner"));
            }
        }
    }
    candidates.push(PathBuf::from("/data/data/com.jarretlabs.tools/cache/jarret-corner"));
    candidates.push(PathBuf::from("/data/user/0/com.jarretlabs.tools/cache/jarret-corner"));
    candidates.push(std::env::temp_dir().join("jarret-corner"));
    candidates.push(PathBuf::from("/data/local/tmp/jarret-corner"));

    for candidate in candidates {
        if probe_writable(&candidate) {
            return candidate;
        }
    }
    std::env::temp_dir()
}

struct SessionStore {
    inner: Mutex<HashMap<String, PathBuf>>,
}

fn sessions() -> &'static SessionStore {
    static SESSIONS: OnceLock<SessionStore> = OnceLock::new();
    SESSIONS.get_or_init(|| SessionStore { inner: Mutex::new(HashMap::new()) })
}

fn session_dir(id: &str) -> Option<PathBuf> {
    sessions().inner.lock().unwrap().get(id).cloned()
}

fn create_session() -> Result<(String, PathBuf), String> {
    create_session_in("spritemap")
}

/// Crea una sesión en una subcarpeta concreta (spritemap, packer...).
fn create_session_in(kind: &str) -> Result<(String, PathBuf), String> {
    let id = new_id("ses");
    let dir = work_root().join(kind).join(&id);
    fs::create_dir_all(&dir).map_err(|e| format!("No pude crear la sesión: {e}"))?;
    sessions().inner.lock().unwrap().insert(id.clone(), dir.clone());
    Ok((id, dir))
}

fn list_session_files(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .map(|rd| {
            rd.filter_map(|e| e.ok())
                .filter(|e| e.path().is_file())
                .map(|e| e.file_name().to_string_lossy().to_string())
                .collect()
        })
        .unwrap_or_default();
    names.sort_by_key(|n| n.to_lowercase());
    names
}

fn base_name(name: &str) -> String {
    name.rsplit(|c| c == '/' || c == '\\')
        .next()
        .unwrap_or(name)
        .trim()
        .to_string()
}

fn ext_lower(name: &str) -> String {
    name.rsplit('.').next().unwrap_or("").to_lowercase()
}

/* ------------------------------------------------------------------ */
/* Helpers HTTP                                                        */
/* ------------------------------------------------------------------ */

fn cors_header() -> Header {
    Header::from_bytes(&b"Access-Control-Allow-Origin"[..], &b"*"[..]).unwrap()
}

fn respond_json<T: Serialize>(status: u16, value: &T) -> Response<Cursor<Vec<u8>>> {
    let body = serde_json::to_vec(value).unwrap_or_else(|_| b"{\"error\":\"serialization failed\"}".to_vec());
    let len = body.len();
    let header = Header::from_bytes(&b"Content-Type"[..], &b"application/json; charset=utf-8"[..]).unwrap();
    Response::new(StatusCode(status), vec![header, cors_header()], Cursor::new(body), Some(len), None)
}

fn respond_bytes(status: u16, content_type: &str, body: impl Into<Vec<u8>>) -> Response<Cursor<Vec<u8>>> {
    let body = body.into();
    let len = body.len();
    let header = Header::from_bytes(&b"Content-Type"[..], content_type.as_bytes()).unwrap();
    Response::new(StatusCode(status), vec![header, cors_header()], Cursor::new(body), Some(len), None)
}

fn respond_preflight() -> Response<Cursor<Vec<u8>>> {
    let allow_methods = Header::from_bytes(&b"Access-Control-Allow-Methods"[..], &b"GET, POST, OPTIONS"[..]).unwrap();
    let allow_headers = Header::from_bytes(&b"Access-Control-Allow-Headers"[..], &b"Content-Type"[..]).unwrap();
    Response::new(
        StatusCode(204),
        vec![cors_header(), allow_methods, allow_headers],
        Cursor::new(Vec::<u8>::new()),
        Some(0),
        None,
    )
}

fn respond_download(status: u16, file_name: &str, body: Vec<u8>) -> Response<Cursor<Vec<u8>>> {
    let len = body.len();
    let safe: String = file_name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ' ') { c } else { '_' })
        .collect();
    let ct = Header::from_bytes(&b"Content-Type"[..], &b"application/octet-stream"[..]).unwrap();
    let cd = Header::from_bytes(
        &b"Content-Disposition"[..],
        format!("attachment; filename=\"{}\"", safe).as_bytes(),
    )
    .unwrap();
    Response::new(StatusCode(status), vec![ct, cd, cors_header()], Cursor::new(body), Some(len), None)
}

fn respond_html(body: &str) -> Response<Cursor<Vec<u8>>> {
    respond_bytes(200, "text/html; charset=utf-8", body.as_bytes().to_vec())
}

fn read_body(req: &mut tiny_http::Request) -> Result<Vec<u8>, String> {
    let mut buf = Vec::new();
    req.as_reader().read_to_end(&mut buf).map_err(|e| format!("No se pudo leer el body: {e}"))?;
    Ok(buf)
}

fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("");
                if let Ok(v) = u8::from_str_radix(hex, 16) {
                    out.push(v);
                    i += 3;
                } else {
                    out.push(b'%');
                    i += 1;
                }
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).to_string()
}

fn query_param(url: &str, key: &str) -> Option<String> {
    let q = url.splitn(2, '?').nth(1)?;
    for pair in q.split('&') {
        let mut it = pair.splitn(2, '=');
        let k = it.next()?;
        let v = it.next().unwrap_or("");
        if k == key {
            return Some(percent_decode(v));
        }
    }
    None
}

fn stem_of(name: &str) -> String {
    let base = base_name(name);
    ["fml", "FML", "fmp", "FMP", "zip", "ZIP"]
        .iter()
        .find_map(|ext| base.strip_suffix(&format!(".{ext}")))
        .unwrap_or(&base)
        .to_string()
}

fn handle_fml_inspect(body: &[u8], name: &str) -> Result<serde_json::Value, String> {
    let info = corner_core::fml::inspect_package(body, name)?;
    Ok(serde_json::json!({ "info": info, "name": name }))
}

fn status_json(id: &str) -> Response<Cursor<Vec<u8>>> {
    let state = { jobs().inner.lock().unwrap().get(id).cloned() };
    match state {
        Some(state) => {
            let g = state.lock().unwrap();
            respond_json(
                200,
                &serde_json::json!({
                    "id": id,
                    "done": g.done,
                    "percent": g.percent,
                    "stage": g.stage,
                    "error": g.error,
                    "ready": g.result.is_some(),
                    "out_name": g.out_name,
                    "out_kind": g.out_kind,
                }),
            )
        }
        None => respond_json(404, &ErrorResponse { error: "Job no encontrado".into() }),
    }
}

/// Guarda un archivo subido (o extrae los PNG/JSON/XML de un ZIP) en la sesión.
fn handle_spritemap_add(dir: &Path, name: &str, body: Vec<u8>) -> Result<Vec<String>, String> {
    if ext_lower(name) == "zip" {
        let mut archive = zip::ZipArchive::new(Cursor::new(body)).map_err(|e| format!("ZIP inválido: {e}"))?;
        let mut added = 0usize;
        for i in 0..archive.len() {
            let mut file = archive.by_index(i).map_err(|e| format!("Error leyendo ZIP: {e}"))?;
            if file.is_dir() {
                continue;
            }
            let entry_name = base_name(file.name());
            let ext = ext_lower(&entry_name);
            if !matches!(ext.as_str(), "png" | "json" | "xml") {
                continue;
            }
            let mut data = Vec::new();
            file.read_to_end(&mut data).map_err(|e| format!("Error leyendo {entry_name}: {e}"))?;
            fs::write(dir.join(&entry_name), data).map_err(|e| format!("No pude guardar {entry_name}: {e}"))?;
            added += 1;
        }
        if added == 0 {
            return Err("El ZIP no contiene PNG, JSON o XML.".into());
        }
    } else {
        let file_name = base_name(name);
        if file_name.is_empty() {
            return Err("Nombre de archivo inválido.".into());
        }
        fs::write(dir.join(&file_name), body).map_err(|e| format!("No pude guardar {file_name}: {e}"))?;
    }
    Ok(list_session_files(dir))
}

#[derive(Deserialize)]
struct SpritemapExportRequest {
    #[serde(default)]
    anims: Vec<spritemap_core::AnimItem>,
    #[serde(default = "default_true")]
    export_frames: bool,
    #[serde(default)]
    export_ase: bool,
    #[serde(default)]
    aseprite_path: String,
    #[serde(default)]
    name: String,
}

fn default_true() -> bool {
    true
}

/* ------------------------------------------------------------------ */
/* Funkier-Pacher!                                                     */
/* ------------------------------------------------------------------ */

/// En el packer guardamos los archivos tal cual llegan (un ZIP completo o las
/// piezas sueltas: imagen, datos de atlas, .tres/.res).
fn handle_packer_add(dir: &Path, name: &str, body: Vec<u8>) -> Result<Vec<String>, String> {
    let file_name = base_name(name);
    if file_name.is_empty() {
        return Err("Nombre de archivo inválido.".into());
    }
    fs::write(dir.join(&file_name), body).map_err(|e| format!("No pude guardar {file_name}: {e}"))?;
    Ok(list_session_files(dir))
}

/// Ruta segura dentro de la sesión (solo el basename, sin traversal).
fn session_file(dir: &Path, name: &str) -> Result<PathBuf, String> {
    let clean = base_name(name);
    if clean.is_empty() {
        return Err("Falta indicar un archivo.".into());
    }
    let path = dir.join(&clean);
    if !path.is_file() {
        return Err(format!("No encontré «{clean}» en la sesión."));
    }
    Ok(path)
}

fn strip_any_ext(name: &str) -> String {
    let base = base_name(name);
    match base.rsplit_once('.') {
        Some((stem, _ext)) if !stem.is_empty() => stem.to_string(),
        _ => base,
    }
}

fn sanitize_output_name(value: &str, fallback: &str) -> String {
    let base = strip_any_ext(value.trim());
    let cleaned: String = base
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | ' ') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let cleaned = cleaned.trim().to_string();
    if cleaned.is_empty() {
        fallback.to_string()
    } else {
        cleaned
    }
}

/// Nombre final del ZIP: si el usuario escribe uno, se respeta (sin duplicar
/// prefijos); si no, se usa el prefijo del modo + el nombre del archivo.
fn output_zip_name(custom: &str, prefix: &str, fallback_stem: &str) -> String {
    if custom.trim().is_empty() {
        format!("{prefix}{fallback_stem}.zip")
    } else {
        format!("{}.zip", sanitize_output_name(custom, "packer"))
    }
}

#[derive(Deserialize)]
struct PackerExportRequest {
    /// `zip` (cintas desde ZIP de frames), `atlas` (PNG + datos) o `godot`.
    #[serde(default)]
    mode: String,
    #[serde(default)]
    zip: String,
    #[serde(default)]
    image: String,
    #[serde(default)]
    data: String,
    #[serde(default)]
    sprite_frames: String,
    #[serde(default = "default_scale")]
    scale: f32,
    #[serde(default)]
    remove_duplicates: bool,
    #[serde(default)]
    name: String,
}

fn default_scale() -> f32 {
    1.0
}

type PackerWork =
    Box<dyn FnOnce(&mut dyn FnMut(u8, &str)) -> Result<Vec<u8>, String> + Send + 'static>;

/* ------------------------------------------------------------------ */
/* Server                                                              */
/* ------------------------------------------------------------------ */

pub fn run_server(port: u16) {
    let addr: SocketAddr = ([127, 0, 0, 1], port).into();
    let server = match Server::http(addr) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("No pude iniciar el servidor en http://{addr}: {e}");
            return;
        }
    };

    println!("Jarret Corner Tools corriendo en http://{addr}");
    println!("  - Main:            http://{addr}/");
    println!("  - FMLDescompacter: http://{addr}/fml");
    println!("  - Spritemap:       http://{addr}/spritemap");
    println!("  - Funkier Pacher:  http://{addr}/packer");
    println!("Ctrl+C para detener.");

    for mut request in server.incoming_requests() {
        let method = request.method().clone();
        let url = request.url().to_string();
        let path = url.split('?').next().unwrap_or("/").to_string();

        let response = match (&method, path.as_str()) {
            (&Method::Get, "/")
            | (&Method::Get, "/index.html")
            | (&Method::Get, "/fml")
            | (&Method::Get, "/spritemap")
            | (&Method::Get, "/packer") => respond_html(INDEX_HTML),
            (&Method::Get, "/style.css") => respond_bytes(200, "text/css; charset=utf-8", STYLE_CSS.as_bytes().to_vec()),
            (&Method::Get, "/app.js") => respond_bytes(200, "application/javascript; charset=utf-8", APP_JS.as_bytes().to_vec()),
            (&Method::Get, "/api/info") => {
                let info = InfoResponse { app: corner_core::app_info(), projects: corner_core::projects() };
                respond_json(200, &info)
            }

            /* ---------------- FMLDescompacter ---------------- */
            (&Method::Post, "/api/fml/inspect") => {
                let name = query_param(&url, "name").unwrap_or_else(|| "file.fml".into());
                match read_body(&mut request).and_then(|b| handle_fml_inspect(&b, &name)) {
                    Ok(resp) => respond_json(200, &resp),
                    Err(err) => respond_json(400, &ErrorResponse { error: err }),
                }
            }
            (&Method::Post, "/api/fml/optimize") => {
                let name = query_param(&url, "name").unwrap_or_else(|| "file.fml".into());
                match read_body(&mut request) {
                    Ok(body) => {
                        let stem = stem_of(&name);
                        let ext = if ext_lower(&name) == "fmp" { "fmp" } else { "fml" };
                        let out_name = format!("{stem}_OPT.{ext}");
                        let (id, state) = new_job(out_name, ext.to_string());
                        spawn_job(state, move |progress| {
                            let r = corner_core::fml::optimize_package_with(&body, &name, progress)?;
                            Ok(r.out_bytes)
                        });
                        respond_json(200, &serde_json::json!({ "id": id }))
                    }
                    Err(err) => respond_json(400, &ErrorResponse { error: err }),
                }
            }
            (&Method::Post, "/api/fml/convert") => {
                let name = query_param(&url, "name").unwrap_or_else(|| "file.fml".into());
                let to = query_param(&url, "to").unwrap_or_else(|| "fmp".into()).to_lowercase();
                if to != "fmp" && to != "fml" {
                    respond_json(400, &ErrorResponse { error: "Parámetro 'to' inválido. Usa 'fmp' o 'fml'.".into() })
                } else {
                    match read_body(&mut request) {
                        Ok(body) => {
                            let stem = stem_of(&name);
                            let out_name = format!("{stem}.{to}");
                            let (id, state) = new_job(out_name, to.clone());
                            spawn_job(state, move |progress| match to.as_str() {
                                "fmp" => corner_core::fml::fml_to_fmp_with(&body, &name, progress).map(|r| r.out_bytes),
                                _ => corner_core::fml::fmp_to_fml_with(&body, &name, progress).map(|r| r.out_bytes),
                            });
                            respond_json(200, &serde_json::json!({ "id": id }))
                        }
                        Err(err) => respond_json(400, &ErrorResponse { error: err }),
                    }
                }
            }

            /* ---------------- Jobs ---------------- */
            (&Method::Get, "/api/job/status") => {
                let id = query_param(&url, "id").unwrap_or_default();
                status_json(&id)
            }
            (&Method::Get, "/api/job/download") => {
                let id = query_param(&url, "id").unwrap_or_default();
                let state = { jobs().inner.lock().unwrap().get(&id).cloned() };
                match state {
                    Some(state) => {
                        let (body, name) = {
                            let mut g = state.lock().unwrap();
                            (g.result.take(), g.out_name.clone())
                        };
                        match body {
                            Some(bytes) => respond_download(200, &name, bytes),
                            None => respond_json(404, &ErrorResponse { error: "Resultado no disponible (descárgalo una sola vez).".into() }),
                        }
                    }
                    None => respond_json(404, &ErrorResponse { error: "Job no encontrado".into() }),
                }
            }

            /* ---------------- Spritemap to Funky ---------------- */
            (&Method::Post, "/api/spritemap/new") => match create_session() {
                Ok((id, _)) => respond_json(200, &serde_json::json!({ "id": id, "files": Vec::<String>::new() })),
                Err(err) => respond_json(500, &ErrorResponse { error: err }),
            },
            (&Method::Post, "/api/spritemap/add") => {
                let id = query_param(&url, "id").unwrap_or_default();
                let name = query_param(&url, "name").unwrap_or_else(|| "file.png".into());
                match session_dir(&id) {
                    None => respond_json(404, &ErrorResponse { error: "Sesión no encontrada.".into() }),
                    Some(dir) => match read_body(&mut request).and_then(|body| handle_spritemap_add(&dir, &name, body)) {
                        Ok(files) => respond_json(
                            200,
                            &serde_json::json!({ "files": files, "count": files.len() }),
                        ),
                        Err(err) => respond_json(400, &ErrorResponse { error: err }),
                    },
                }
            }
            (&Method::Get, "/api/spritemap/list") => {
                let id = query_param(&url, "id").unwrap_or_default();
                match session_dir(&id) {
                    Some(dir) => {
                        let files = list_session_files(&dir);
                        respond_json(200, &serde_json::json!({ "files": files, "count": files.len() }))
                    }
                    None => respond_json(404, &ErrorResponse { error: "Sesión no encontrada.".into() }),
                }
            }
            (&Method::Post, "/api/spritemap/remove") => {
                let id = query_param(&url, "id").unwrap_or_default();
                let name = query_param(&url, "name").unwrap_or_default();
                match session_dir(&id) {
                    Some(dir) => {
                        let target = dir.join(base_name(&name));
                        if target.is_file() {
                            let _ = fs::remove_file(target);
                        }
                        let files = list_session_files(&dir);
                        respond_json(200, &serde_json::json!({ "files": files, "count": files.len() }))
                    }
                    None => respond_json(404, &ErrorResponse { error: "Sesión no encontrada.".into() }),
                }
            }
            (&Method::Post, "/api/spritemap/clear") => {
                let id = query_param(&url, "id").unwrap_or_default();
                match session_dir(&id) {
                    Some(dir) => {
                        for name in list_session_files(&dir) {
                            let _ = fs::remove_file(dir.join(name));
                        }
                        respond_json(200, &serde_json::json!({ "files": Vec::<String>::new(), "count": 0 }))
                    }
                    None => respond_json(404, &ErrorResponse { error: "Sesión no encontrada.".into() }),
                }
            }
            (&Method::Get, "/api/spritemap/scan") => {
                let id = query_param(&url, "id").unwrap_or_default();
                match session_dir(&id) {
                    Some(dir) => {
                        let analysis = spritemap_core::service::analyze_dir(&dir);
                        respond_json(200, &analysis)
                    }
                    None => respond_json(404, &ErrorResponse { error: "Sesión no encontrada.".into() }),
                }
            }
            (&Method::Get, "/api/spritemap/atlas") => {
                let id = query_param(&url, "id").unwrap_or_default();
                match session_dir(&id) {
                    Some(dir) => {
                        let analysis = spritemap_core::service::analyze_dir(&dir);
                        if analysis.atlas_png.is_empty() {
                            respond_json(404, &ErrorResponse { error: "No hay PNG de atlas en la sesión.".into() })
                        } else {
                            match fs::read(&analysis.atlas_png) {
                                Ok(bytes) => respond_bytes(200, "image/png", bytes),
                                Err(err) => respond_json(400, &ErrorResponse { error: format!("No pude leer el atlas: {err}") }),
                            }
                        }
                    }
                    None => respond_json(404, &ErrorResponse { error: "Sesión no encontrada.".into() }),
                }
            }
            (&Method::Post, "/api/spritemap/export") => {
                let id = query_param(&url, "id").unwrap_or_default();
                match read_body(&mut request) {
                    Err(err) => respond_json(400, &ErrorResponse { error: err }),
                    Ok(body) => match serde_json::from_slice::<SpritemapExportRequest>(&body) {
                        Err(e) => respond_json(400, &ErrorResponse { error: format!("Solicitud inválida: {e}") }),
                        Ok(req) => match session_dir(&id) {
                            None => respond_json(404, &ErrorResponse { error: "Sesión no encontrada.".into() }),
                            Some(dir) => {
                                let stem = if req.name.trim().is_empty() {
                                    "spritemap_funky".to_string()
                                } else {
                                    base_name(req.name.trim()).trim_end_matches(".zip").to_string()
                                };
                                let out_name = format!("{stem}.zip");
                                let (job_id, state) = new_job(out_name, "zip".to_string());
                                let anims = req.anims;
                                let export_frames = req.export_frames;
                                let export_ase = req.export_ase;
                                let aseprite = req.aseprite_path;
                                spawn_job(state, move |progress| {
                                    let out_dir = dir.join("out");
                                    spritemap_core::service::export_to_zip(
                                        &dir,
                                        &out_dir,
                                        &anims,
                                        export_frames,
                                        export_ase,
                                        &aseprite,
                                        progress,
                                    )
                                });
                                respond_json(200, &serde_json::json!({ "id": job_id }))
                            }
                        },
                    },
                }
            }

            /* ---------------- Funkier-Pacher! ---------------- */
            (&Method::Post, "/api/packer/new") => match create_session_in("packer") {
                Ok((id, _)) => respond_json(200, &serde_json::json!({ "id": id, "files": Vec::<String>::new() })),
                Err(err) => respond_json(500, &ErrorResponse { error: err }),
            },
            (&Method::Post, "/api/packer/add") => {
                let id = query_param(&url, "id").unwrap_or_default();
                let name = query_param(&url, "name").unwrap_or_else(|| "archivo.bin".into());
                match session_dir(&id) {
                    None => respond_json(404, &ErrorResponse { error: "Sesión no encontrada.".into() }),
                    Some(dir) => match read_body(&mut request).and_then(|body| handle_packer_add(&dir, &name, body)) {
                        Ok(files) => respond_json(
                            200,
                            &serde_json::json!({ "files": files, "count": files.len() }),
                        ),
                        Err(err) => respond_json(400, &ErrorResponse { error: err }),
                    },
                }
            }
            (&Method::Get, "/api/packer/list") => {
                let id = query_param(&url, "id").unwrap_or_default();
                match session_dir(&id) {
                    Some(dir) => {
                        let files = list_session_files(&dir);
                        respond_json(200, &serde_json::json!({ "files": files, "count": files.len() }))
                    }
                    None => respond_json(404, &ErrorResponse { error: "Sesión no encontrada.".into() }),
                }
            }
            (&Method::Post, "/api/packer/remove") => {
                let id = query_param(&url, "id").unwrap_or_default();
                let name = query_param(&url, "name").unwrap_or_default();
                match session_dir(&id) {
                    Some(dir) => {
                        let target = dir.join(base_name(&name));
                        if target.is_file() {
                            let _ = fs::remove_file(target);
                        }
                        let files = list_session_files(&dir);
                        respond_json(200, &serde_json::json!({ "files": files, "count": files.len() }))
                    }
                    None => respond_json(404, &ErrorResponse { error: "Sesión no encontrada.".into() }),
                }
            }
            (&Method::Post, "/api/packer/clear") => {
                let id = query_param(&url, "id").unwrap_or_default();
                match session_dir(&id) {
                    Some(dir) => {
                        for name in list_session_files(&dir) {
                            let _ = fs::remove_file(dir.join(name));
                        }
                        respond_json(200, &serde_json::json!({ "files": Vec::<String>::new(), "count": 0 }))
                    }
                    None => respond_json(404, &ErrorResponse { error: "Sesión no encontrada.".into() }),
                }
            }
            (&Method::Post, "/api/packer/export") => {
                let id = query_param(&url, "id").unwrap_or_default();
                match read_body(&mut request) {
                    Err(err) => respond_json(400, &ErrorResponse { error: err }),
                    Ok(body) => match serde_json::from_slice::<PackerExportRequest>(&body) {
                        Err(e) => respond_json(400, &ErrorResponse { error: format!("Solicitud inválida: {e}") }),
                        Ok(req) => match session_dir(&id) {
                            None => respond_json(404, &ErrorResponse { error: "Sesión no encontrada.".into() }),
                            Some(dir) => {
                                let mode = req.mode.trim().to_ascii_lowercase();
                                let scale = req.scale.clamp(0.25, 1.0);
                                let remove_duplicates = req.remove_duplicates;
                                let custom_name = req.name.trim().to_string();

                                let prepared = (|| -> Result<(String, PackerWork), String> {
                                    match mode.as_str() {
                                        "zip" => {
                                            let zip_path = session_file(&dir, &req.zip)?;
                                            let zip_name = base_name(&req.zip);
                                            let out_name = output_zip_name(
                                                &custom_name,
                                                "TJ-",
                                                &strip_any_ext(&zip_name),
                                            );
                                            let work: PackerWork = Box::new(move |progress| {
                                                let bytes = fs::read(&zip_path)
                                                    .map_err(|e| format!("No pude leer el ZIP: {e}"))?;
                                                funkier_packer::service::pack_frames_zip(
                                                    &bytes,
                                                    &zip_name,
                                                    scale,
                                                    remove_duplicates,
                                                    progress,
                                                )
                                                .map(|r| r.zip)
                                            });
                                            Ok((out_name, work))
                                        }
                                        "atlas" => {
                                            let image_path = session_file(&dir, &req.image)?;
                                            let data_path = session_file(&dir, &req.data)?;
                                            let image_name = base_name(&req.image);
                                            let data_name = base_name(&req.data);
                                            let out_name = output_zip_name(
                                                &custom_name,
                                                "TJ_",
                                                &strip_any_ext(&image_name),
                                            );
                                            let work: PackerWork = Box::new(move |progress| {
                                                let image = fs::read(&image_path)
                                                    .map_err(|e| format!("No pude leer la imagen: {e}"))?;
                                                let data = fs::read(&data_path)
                                                    .map_err(|e| format!("No pude leer los datos del atlas: {e}"))?;
                                                funkier_packer::service::pack_atlas(
                                                    &image,
                                                    &image_name,
                                                    &data,
                                                    &data_name,
                                                    scale,
                                                    remove_duplicates,
                                                    progress,
                                                )
                                                .map(|r| r.zip)
                                            });
                                            Ok((out_name, work))
                                        }
                                        "godot" => {
                                            if !req.zip.trim().is_empty() {
                                                let zip_path = session_file(&dir, &req.zip)?;
                                                let zip_name = base_name(&req.zip);
                                                let out_name = output_zip_name(
                                                    &custom_name,
                                                    "TJ-godot-",
                                                    &strip_any_ext(&zip_name),
                                                );
                                                let work: PackerWork = Box::new(move |progress| {
                                                    let bytes = fs::read(&zip_path)
                                                        .map_err(|e| format!("No pude leer el ZIP: {e}"))?;
                                                    funkier_packer::service::pack_godot_zip(
                                                        &bytes,
                                                        &zip_name,
                                                        scale,
                                                        remove_duplicates,
                                                        progress,
                                                    )
                                                    .map(|r| r.zip)
                                                });
                                                Ok((out_name, work))
                                            } else {
                                                let frames_path = session_file(&dir, &req.sprite_frames)?;
                                                let image_path = session_file(&dir, &req.image)?;
                                                let frames_name = base_name(&req.sprite_frames);
                                                let out_name = output_zip_name(
                                                    &custom_name,
                                                    "TJ-godot-",
                                                    &strip_any_ext(&frames_name),
                                                );
                                                let work: PackerWork = Box::new(move |progress| {
                                                    let frames = fs::read(&frames_path)
                                                        .map_err(|e| format!("No pude leer el SpriteFrames: {e}"))?;
                                                    let image = fs::read(&image_path)
                                                        .map_err(|e| format!("No pude leer la imagen: {e}"))?;
                                                    funkier_packer::service::pack_godot_single(
                                                        &image,
                                                        &frames,
                                                        &frames_name,
                                                        scale,
                                                        remove_duplicates,
                                                        progress,
                                                    )
                                                    .map(|r| r.zip)
                                                });
                                                Ok((out_name, work))
                                            }
                                        }
                                        other => Err(format!(
                                            "Modo «{other}» inválido. Usa zip, atlas o godot."
                                        )),
                                    }
                                })();

                                match prepared {
                                    Err(err) => respond_json(400, &ErrorResponse { error: err }),
                                    Ok((out_name, work)) => {
                                        let (job_id, state) = new_job(out_name, "zip".to_string());
                                        spawn_job(state, work);
                                        respond_json(200, &serde_json::json!({ "id": job_id }))
                                    }
                                }
                            }
                        },
                    },
                }
            }

            (&Method::Options, _) => respond_preflight(),
            (&Method::Get, "/health") => respond_bytes(200, "text/plain; charset=utf-8", b"ok".to_vec()),
            _ => respond_json(404, &ErrorResponse { error: format!("Ruta no encontrada: {method} {path}") }),
        };

        if let Err(e) = request.respond(response) {
            eprintln!("Error respondiendo {method} {path}: {e}");
        }
    }
}

pub fn default_port() -> u16 {
    std::env::var("PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(8000)
}
