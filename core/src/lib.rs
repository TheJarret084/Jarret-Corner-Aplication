use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::{Cursor, Read, Write};
use zip::write::FileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

pub mod fml;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppInfo {
    pub name: String,
    pub description: String,
    pub version: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectInfo {
    pub id: String,
    pub title: String,
    pub description: String,
    pub route: String,
}

pub fn app_info() -> AppInfo {
    AppInfo {
        name: "Jarret Corner 2".to_string(),
        description: "Version en Rust (core compartido) para escritorio/movil/web.".to_string(),
        version: env!("CARGO_PKG_VERSION").to_string(),
    }
}

pub fn projects() -> Vec<ProjectInfo> {
    vec![
        ProjectInfo {
            id: "main".to_string(),
            title: "Main".to_string(),
            description: "Portada principal de Jarret Corner.".to_string(),
            route: "/".to_string(),
        },
        ProjectInfo {
            id: "fnmm-descompacter".to_string(),
            title: "FNMM-Descompacter".to_string(),
            description: "Extrae sprites de .FNMM y reconstruye el nivel.".to_string(),
            route: "/fnmm".to_string(),
        },
        ProjectInfo {
            id: "fml".to_string(),
            title: "FMLDescompacter".to_string(),
            description: "Abre .FML, optimiza PNGs y convierte FML <-> FMP.".to_string(),
            route: "/fml".to_string(),
        },
    ]
}

#[derive(Debug, Clone, Serialize)]
pub struct ExtractResult {
    pub zip_bytes: Vec<u8>,
    pub mapping: BTreeMap<String, String>,
    pub logs: Vec<String>,
    pub png_count: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct RebuildResult {
    pub fnmm_bytes: Vec<u8>,
    pub logs: Vec<String>,
    pub replaced: usize,
    pub kept: usize,
}

fn is_png(name: &str) -> bool {
    name.to_lowercase().ends_with(".png")
}

pub fn extract_sprites(fnmm_bytes: &[u8]) -> Result<ExtractResult, String> {
    let mut archive = ZipArchive::new(Cursor::new(fnmm_bytes)).map_err(|e| format!("No se pudo abrir el FNMM: {e}"))?;
    let mut writer = ZipWriter::new(Cursor::new(Vec::<u8>::new()));
    let options = FileOptions::default().compression_method(CompressionMethod::Deflated);

    let mut mapping: BTreeMap<String, String> = BTreeMap::new();
    let mut logs: Vec<String> = Vec::new();

    let mut png_names: Vec<String> = Vec::new();
    for i in 0..archive.len() {
        let file = archive.by_index(i).map_err(|e| format!("Error leyendo entrada: {e}"))?;
        if !file.is_dir() && is_png(file.name()) {
            png_names.push(file.name().to_string());
        }
    }

    logs.push(format!("Archivos PNG encontrados: {}", png_names.len()));

    for (i, name) in png_names.iter().enumerate() {
        let mut file = archive.by_name(name).map_err(|e| format!("No se pudo leer {name}: {e}"))?;
        let mut data = Vec::new();
        file.read_to_end(&mut data).map_err(|e| format!("No se pudo leer bytes de {name}: {e}"))?;

        let simple_name = format!("{i}.png");
        writer.start_file(&simple_name, options).map_err(|e| format!("No se pudo escribir {simple_name}: {e}"))?;
        writer.write_all(&data).map_err(|e| format!("No se pudo escribir datos de {simple_name}: {e}"))?;
        mapping.insert(simple_name.clone(), name.clone());
        logs.push(format!("Procesado: {name} -> {simple_name}"));
    }

    let mapping_json = serde_json::to_string_pretty(&mapping).map_err(|e| format!("No se pudo serializar mapping.json: {e}"))?;
    writer.start_file("mapping.json", options).map_err(|e| format!("No se pudo crear mapping.json: {e}"))?;
    writer.write_all(mapping_json.as_bytes()).map_err(|e| format!("No se pudo escribir mapping.json: {e}"))?;

    let cursor = writer.finish().map_err(|e| format!("No se pudo finalizar ZIP: {e}"))?;
    let out_buf = cursor.into_inner();

    let png_count = mapping.len();
    logs.push("Extracción completada.".to_string());

    Ok(ExtractResult {
        zip_bytes: out_buf,
        mapping,
        logs,
        png_count,
    })
}

pub fn rebuild_fnmm(original_fnmm_bytes: &[u8], optimized_zip_bytes: &[u8]) -> Result<RebuildResult, String> {
    let mut optimized = ZipArchive::new(Cursor::new(optimized_zip_bytes)).map_err(|e| format!("No se pudo abrir ZIP optimizado: {e}"))?;
    let mut original = ZipArchive::new(Cursor::new(original_fnmm_bytes)).map_err(|e| format!("No se pudo abrir FNMM original: {e}"))?;

    // Read mapping.json
    let mut mapping_file = optimized.by_name("mapping.json").map_err(|_| "El ZIP optimizado no contiene un mapping.json".to_string())?;
    let mut mapping_text = String::new();
    mapping_file.read_to_string(&mut mapping_text).map_err(|e| format!("No se pudo leer mapping.json: {e}"))?;
    drop(mapping_file);
    let mapping: BTreeMap<String, String> = serde_json::from_str(&mapping_text).map_err(|e| format!("mapping.json invalido: {e}"))?;

    // Reverse lookup: original_name -> simple_name
    let mut reverse: BTreeMap<String, String> = BTreeMap::new();
    for (simple, original_name) in &mapping {
        reverse.insert(original_name.clone(), simple.clone());
    }

    let mut writer = ZipWriter::new(Cursor::new(Vec::<u8>::new()));
    let options = FileOptions::default().compression_method(CompressionMethod::Deflated);

    let mut logs: Vec<String> = Vec::new();
    let mut replaced: usize = 0;
    let mut kept: usize = 0;

    for i in 0..original.len() {
        let mut file = original.by_index(i).map_err(|e| format!("Error leyendo FNMM original: {e}"))?;
        if file.is_dir() {
            continue;
        }
        let name = file.name().to_string();
        let data: Vec<u8> = if let Some(simple_name) = reverse.get(&name) {
            // try to read replacement
            match optimized.by_name(simple_name) {
                Ok(mut rep_file) => {
                    let mut buf = Vec::new();
                    rep_file.read_to_end(&mut buf).map_err(|e| format!("No se pudo leer reemplazo {simple_name}: {e}"))?;
                    logs.push(format!("Reemplazado: {name}"));
                    replaced += 1;
                    buf
                }
                Err(_) => {
                    let mut buf = Vec::new();
                    file.read_to_end(&mut buf).map_err(|e| format!("No se pudo leer original {name}: {e}"))?;
                    logs.push(format!("Conservado original (faltaba en ZIP): {name}"));
                    kept += 1;
                    buf
                }
            }
        } else {
            let mut buf = Vec::new();
            file.read_to_end(&mut buf).map_err(|e| format!("No se pudo leer original {name}: {e}"))?;
            logs.push(format!("Conservado original: {name}"));
            kept += 1;
            buf
        };

        writer.start_file(&name, options).map_err(|e| format!("No se pudo escribir {name}: {e}"))?;
        writer.write_all(&data).map_err(|e| format!("No se pudo escribir datos de {name}: {e}"))?;
    }

    let cursor = writer.finish().map_err(|e| format!("No se pudo finalizar FNMM: {e}"))?;
    let out_buf = cursor.into_inner();
    logs.push("FNMM reconstruido exitosamente.".to_string());

    Ok(RebuildResult {
        fnmm_bytes: out_buf,
        logs,
        replaced,
        kept,
    })
}
