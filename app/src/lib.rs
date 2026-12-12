use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use serde::{Deserialize, Serialize};
use std::io::Cursor;
use std::net::SocketAddr;
use tiny_http::{Header, Method, Response, Server, StatusCode};

static INDEX_HTML: &str = include_str!("../static/index.html");
static STYLE_CSS: &str = include_str!("../static/style.css");
static APP_JS: &str = include_str!("../static/app.js");

#[derive(Serialize)]
struct InfoResponse {
    app: corner_core::AppInfo,
    projects: Vec<corner_core::ProjectInfo>,
}
#[derive(Serialize)]
struct ErrorResponse { error: String }
#[derive(Serialize)]
struct ExtractResponse {
    zip_base64: String,
    mapping: std::collections::BTreeMap<String, String>,
    logs: Vec<String>,
    png_count: usize,
}
#[derive(Deserialize)]
struct RebuildRequest {
    original_fnmm_base64: String,
    optimized_zip_base64: String,
}
#[derive(Serialize)]
struct RebuildResponse {
    fnmm_base64: String,
    logs: Vec<String>,
    replaced: usize,
    kept: usize,
}
#[derive(Serialize)]
struct FmlInspectResponse { info: corner_core::fml::PackageInfo, name: String }
#[derive(Serialize)]
struct FmlOptimizeResponse {
    out_base64: String,
    logs: Vec<String>,
    original_png_bytes: u64,
    optimized_png_bytes: u64,
    png_count: usize,
    out_name: String,
}
#[derive(Serialize)]
struct FmlConvertResponse {
    out_base64: String,
    logs: Vec<String>,
    out_kind: String,
    out_name: String,
}

fn respond_json<T: Serialize>(status: u16, value: &T) -> Response<Cursor<Vec<u8>>> {
    let body = serde_json::to_vec(value).unwrap_or_else(|_| b"{\"error\":\"serialization failed\"}".to_vec());
    let len = body.len();
    let header = Header::from_bytes(&b"Content-Type"[..], &b"application/json; charset=utf-8"[..]).unwrap();
    Response::new(StatusCode(status), vec![header], Cursor::new(body), Some(len), None)
}
fn respond_bytes(status: u16, content_type: &str, body: impl Into<Vec<u8>>) -> Response<Cursor<Vec<u8>>> {
    let body = body.into();
    let len = body.len();
    let header = Header::from_bytes(&b"Content-Type"[..], content_type.as_bytes()).unwrap();
    Response::new(StatusCode(status), vec![header], Cursor::new(body), Some(len), None)
}
fn respond_html(body: &str) -> Response<Cursor<Vec<u8>>> {
    respond_bytes(200, "text/html; charset=utf-8", body.as_bytes().to_vec())
}
fn read_body(req: &mut tiny_http::Request) -> Result<Vec<u8>, String> {
    let mut buf = Vec::new();
    req.as_reader().read_to_end(&mut buf).map_err(|e| format!("No se pudo leer el body: {e}"))?;
    Ok(buf)
}
fn query_param(url: &str, key: &str) -> Option<String> {
    let q = url.splitn(2, '?').nth(1)?;
    for pair in q.split('&') {
        let mut it = pair.splitn(2, '=');
        let k = it.next()?;
        let v = it.next().unwrap_or("");
        if k == key {
            // minimal percent decode for spaces and basic chars
            let decoded = v.replace('+', " ").replace("%20", " ").replace("%28", "(").replace("%29", ")").replace("%2F", "/").replace("%5C", "\\");
            return Some(decoded);
        }
    }
    None
}

fn handle_extract(body: &[u8]) -> Result<ExtractResponse, String> {
    let result = corner_core::extract_sprites(body)?;
    Ok(ExtractResponse { zip_base64: B64.encode(&result.zip_bytes), mapping: result.mapping, logs: result.logs, png_count: result.png_count })
}
fn handle_rebuild(body: &[u8]) -> Result<RebuildResponse, String> {
    let req: RebuildRequest = serde_json::from_slice(body).map_err(|e| format!("JSON invalido: {e}"))?;
    let original = B64.decode(req.original_fnmm_base64.as_bytes()).map_err(|e| format!("Base64 FNMM invalido: {e}"))?;
    let optimized = B64.decode(req.optimized_zip_base64.as_bytes()).map_err(|e| format!("Base64 ZIP invalido: {e}"))?;
    let result = corner_core::rebuild_fnmm(&original, &optimized)?;
    Ok(RebuildResponse { fnmm_base64: B64.encode(&result.fnmm_bytes), logs: result.logs, replaced: result.replaced, kept: result.kept })
}
fn handle_fml_inspect(body: &[u8], name: &str) -> Result<FmlInspectResponse, String> {
    let info = corner_core::fml::inspect_package(body, name)?;
    Ok(FmlInspectResponse { info, name: name.to_string() })
}
fn handle_fml_optimize(body: &[u8], name: &str) -> Result<FmlOptimizeResponse, String> {
    let result = corner_core::fml::optimize_package(body, name)?;
    let base = name.rsplit('/').next().unwrap_or(name);
    let lower = base.to_lowercase();
    let (stem, ext) = if lower.ends_with(".fmp") {
        (&base[..base.len()-4], "fmp")
    } else if lower.ends_with(".fml") {
        (&base[..base.len()-4], "fml")
    } else {
        (base, "fml")
    };
    let out_name = format!("{stem}_OPT.{ext}");
    Ok(FmlOptimizeResponse { out_base64: B64.encode(&result.out_bytes), logs: result.logs, original_png_bytes: result.original_png_bytes, optimized_png_bytes: result.optimized_png_bytes, png_count: result.png_count, out_name })
}
fn handle_fml_convert(body: &[u8], name: &str, to: &str) -> Result<FmlConvertResponse, String> {
    let to = to.to_lowercase();
    let base = name.rsplit('/').next().unwrap_or(name);
    let stem = base
        .strip_suffix(".fml").or_else(|| base.strip_suffix(".FML"))
        .or_else(|| base.strip_suffix(".fmp")).or_else(|| base.strip_suffix(".FMP"))
        .unwrap_or(base);
    let (result, out_name) = match to.as_str() {
        "fmp" => {
            let r = corner_core::fml::fml_to_fmp(body, name)?;
            (r, format!("{stem}.fmp"))
        }
        "fml" => {
            let r = corner_core::fml::fmp_to_fml(body, name)?;
            (r, format!("{stem}.fml"))
        }
        _ => return Err("Parámetro 'to' inválido. Usa 'fmp' o 'fml'.".into()),
    };
    Ok(FmlConvertResponse { out_base64: B64.encode(&result.out_bytes), logs: result.logs, out_kind: result.out_kind, out_name })
}

pub fn run_server(port: u16) {
    let addr: SocketAddr = ([127, 0, 0, 1], port).into();
    let server = match Server::http(addr) {
        Ok(s) => s,
        Err(e) => { eprintln!("No pude iniciar el servidor en http://{addr}: {e}"); return; }
    };

    println!("Jarret Corner 2 corriendo en http://{addr}");
    println!("  - Main:  http://{addr}/");
    println!("  - FNMM:  http://{addr}/fnmm");
    println!("  - FML:   http://{addr}/fml");
    println!("Ctrl+C para detener.");

    for mut request in server.incoming_requests() {
        let method = request.method().clone();
        let url = request.url().to_string();
        let path = url.split('?').next().unwrap_or("/").to_string();

        let response = match (&method, path.as_str()) {
            (&Method::Get, "/") | (&Method::Get, "/index.html") | (&Method::Get, "/fnmm") | (&Method::Get, "/fml") => respond_html(INDEX_HTML),
            (&Method::Get, "/style.css") => respond_bytes(200, "text/css; charset=utf-8", STYLE_CSS.as_bytes().to_vec()),
            (&Method::Get, "/app.js") => respond_bytes(200, "application/javascript; charset=utf-8", APP_JS.as_bytes().to_vec()),
            (&Method::Get, "/api/info") => {
                let info = InfoResponse { app: corner_core::app_info(), projects: corner_core::projects() };
                respond_json(200, &info)
            }
            (&Method::Post, "/api/fnmm/extract") => {
                match read_body(&mut request).and_then(|b| handle_extract(&b)) {
                    Ok(resp) => { let _ = request.respond(respond_json(200, &resp)); continue; }
                    Err(err) => respond_json(400, &ErrorResponse { error: err }),
                }
            }
            (&Method::Post, "/api/fnmm/rebuild") => {
                match read_body(&mut request).and_then(|b| handle_rebuild(&b)) {
                    Ok(resp) => { let _ = request.respond(respond_json(200, &resp)); continue; }
                    Err(err) => respond_json(400, &ErrorResponse { error: err }),
                }
            }
            (&Method::Post, "/api/fml/inspect") => {
                let name = query_param(&url, "name").unwrap_or_else(|| "file.fml".into());
                match read_body(&mut request).and_then(|b| handle_fml_inspect(&b, &name)) {
                    Ok(resp) => { let _ = request.respond(respond_json(200, &resp)); continue; }
                    Err(err) => respond_json(400, &ErrorResponse { error: err }),
                }
            }
            (&Method::Post, "/api/fml/optimize") => {
                let name = query_param(&url, "name").unwrap_or_else(|| "file.fml".into());
                match read_body(&mut request).and_then(|b| handle_fml_optimize(&b, &name)) {
                    Ok(resp) => { let _ = request.respond(respond_json(200, &resp)); continue; }
                    Err(err) => respond_json(400, &ErrorResponse { error: err }),
                }
            }
            (&Method::Post, "/api/fml/convert") => {
                let name = query_param(&url, "name").unwrap_or_else(|| "file".into());
                let to = query_param(&url, "to").unwrap_or_else(|| "fmp".into());
                match read_body(&mut request).and_then(|b| handle_fml_convert(&b, &name, &to)) {
                    Ok(resp) => { let _ = request.respond(respond_json(200, &resp)); continue; }
                    Err(err) => respond_json(400, &ErrorResponse { error: err }),
                }
            }
            (&Method::Get, "/health") => respond_bytes(200, "text/plain; charset=utf-8", b"ok".to_vec()),
            _ => respond_json(404, &ErrorResponse { error: format!("Ruta no encontrada: {method} {}", path) }),
        };

        if let Err(e) = request.respond(response) {
            eprintln!("Error respondiendo {method} {path}: {e}");
        }
    }
}

pub fn default_port() -> u16 {
    std::env::var("PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(8000)
}
