//! Orquestación para la UI web: analizar una carpeta de proyecto, exportar
//! las animaciones seleccionadas y devolver un ZIP en memoria.

use std::fs;
use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::Value;
use zip::write::FileOptions;
use zip::{CompressionMethod, ZipWriter};

use crate::animlist::{refresh_anims, scan_paths, AnimItem, ProjectPaths};
use crate::exporter::{run_export, ExportRequest};

#[derive(Debug, Clone, Serialize)]
pub struct Analysis {
    pub paths: ProjectPaths,
    pub anims: Vec<AnimItem>,
    pub atlas_png: String,
    pub has_animation: bool,
    pub has_atlas: bool,
    pub has_png: bool,
}

/// Detecta los archivos de un proyecto y su lista de animaciones.
pub fn analyze_dir(dir: &Path) -> Analysis {
    let mut paths = scan_paths(&[dir.to_string_lossy().to_string()]);
    let anims = refresh_anims(&paths);
    let mut atlas_png = String::new();

    if !paths.atlas_json.is_empty() {
        if let Ok(text) = crate::utils::read_file_strip_bom(&paths.atlas_json) {
            if let Ok(value) = serde_json::from_str::<Value>(&text) {
                let image = value
                    .pointer("/ATLAS/meta/image")
                    .and_then(Value::as_str)
                    .unwrap_or("spritemap1.png");
                let candidate = Path::new(&paths.atlas_json)
                    .parent()
                    .unwrap_or_else(|| Path::new(""))
                    .join(image);
                if candidate.is_file() {
                    atlas_png = candidate.to_string_lossy().to_string();
                }
            }
        }
    }
    if atlas_png.is_empty() {
        atlas_png = paths.atlas_png.clone();
    }
    if atlas_png.is_empty() {
        if let Some(p) = find_first_with_ext(dir, "png") {
            atlas_png = p.to_string_lossy().to_string();
            if paths.atlas_png.is_empty() {
                paths.atlas_png = atlas_png.clone();
            }
        }
    }

    Analysis {
        has_animation: !paths.anim_json.is_empty(),
        has_atlas: !paths.atlas_json.is_empty(),
        has_png: !atlas_png.is_empty(),
        paths,
        atlas_png,
        anims,
    }
}

fn find_first_with_ext(dir: &Path, ext: &str) -> Option<PathBuf> {
    let mut files: Vec<PathBuf> = fs::read_dir(dir)
        .ok()?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.is_file()
                && p.extension()
                    .map(|e| e.to_string_lossy().eq_ignore_ascii_case(ext))
                    .unwrap_or(false)
        })
        .collect();
    files.sort();
    files.into_iter().next()
}

/// Si el PNG del atlas no tiene el nombre que espera spritemap1.json, copia el
/// primer PNG disponible con el nombre correcto para que `run_export` lo lea.
fn ensure_atlas_png(dir: &Path, paths: &ProjectPaths, atlas_png: &str) -> Result<(), String> {
    if paths.atlas_json.is_empty() {
        return Err("Falta spritemap1.json".into());
    }
    let text = crate::utils::read_file_strip_bom(&paths.atlas_json)?;
    let value: Value = serde_json::from_str(&text).map_err(|e| format!("spritemap1.json inválido: {e}"))?;
    let image = value
        .pointer("/ATLAS/meta/image")
        .and_then(Value::as_str)
        .unwrap_or("spritemap1.png")
        .to_string();
    let expected = Path::new(&paths.atlas_json)
        .parent()
        .unwrap_or_else(|| Path::new(""))
        .join(&image);

    if expected.is_file() {
        return Ok(());
    }
    if atlas_png.is_empty() {
        return Err(format!("No encontré el PNG del atlas ({image})"));
    }
    fs::copy(atlas_png, &expected)
        .map_err(|e| format!("No pude preparar el PNG del atlas como {image}: {e}"))?;
    let _ = dir;
    Ok(())
}

/// Exporta las animaciones seleccionadas a `out_dir` y devuelve un ZIP en memoria.
pub fn export_to_zip(
    dir: &Path,
    out_dir: &Path,
    anims: &[AnimItem],
    export_frames: bool,
    export_ase: bool,
    aseprite_path: &str,
    progress: &mut dyn FnMut(u8, &str),
) -> Result<Vec<u8>, String> {
    progress(2, "Analizando proyecto");
    let analysis = analyze_dir(dir);
    if !analysis.has_animation {
        return Err("Falta Animation.json".into());
    }
    if !analysis.has_atlas {
        return Err("Falta spritemap1.json".into());
    }
    ensure_atlas_png(dir, &analysis.paths, &analysis.atlas_png)?;

    if !export_frames && !export_ase {
        return Err("Activa al menos una salida (PNG o .ase).".into());
    }
    if export_ase && aseprite_path.trim().is_empty() {
        return Err("Para exportar .ase indica la ruta de Aseprite.".into());
    }

    // La lista seleccionada se escribe fuera de la carpeta escaneada para no
    // contaminar futuros análisis.
    let session_name = dir
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "session".to_string());
    let temp_xml = dir
        .parent()
        .unwrap_or(dir)
        .join(format!("__anims_selected_{session_name}.xml"));
    let xml_path = if !anims.is_empty() {
        write_anims_xml(&temp_xml, anims)?;
        temp_xml.to_string_lossy().to_string()
    } else {
        analysis.paths.xml.clone()
    };

    if out_dir.exists() {
        let _ = fs::remove_dir_all(out_dir);
    }
    fs::create_dir_all(out_dir).map_err(|e| format!("No pude crear la salida: {e}"))?;

    progress(5, "Exportando frames");
    let request = ExportRequest {
        animation_path: analysis.paths.anim_json.clone(),
        atlas_path: analysis.paths.atlas_json.clone(),
        out_dir: out_dir.to_string_lossy().to_string(),
        xml_path,
        aseprite_path: aseprite_path.to_string(),
        export_ase,
        export_frames,
    };

    let (code, log) = run_export(&request, |current, total, anim| {
        let percent = if total > 0 {
            5 + ((current.max(0) as u32 * 88) / total.max(1) as u32) as u8
        } else {
            20
        };
        let stage = if anim.is_empty() {
            "Exportando frames".to_string()
        } else {
            format!("Exportando {anim}")
        };
        progress(percent.min(93), &stage);
    });

    let _ = fs::remove_file(&temp_xml);

    if code != 0 {
        return Err(format!("La exportación falló (código {code}).\n{log}"));
    }

    progress(95, "Comprimiendo ZIP");
    let zip = zip_dir(out_dir, log.as_bytes())?;
    progress(99, "Listo");
    Ok(zip)
}

fn write_anims_xml(path: &Path, items: &[AnimItem]) -> Result<(), String> {
    let mut xml = String::from("<character>\n");
    for item in items {
        xml.push_str(&format!(
            "  <anim name=\"{}\" anim=\"{}\"",
            xml_escape(&item.name),
            xml_escape(&item.source)
        ));
        if !item.indices.is_empty() {
            xml.push_str(&format!(" indices=\"{}\"", xml_escape(&item.indices)));
        }
        xml.push_str("/>\n");
    }
    xml.push_str("</character>\n");
    fs::write(path, xml).map_err(|e| format!("No pude escribir la selección: {e}"))
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn zip_dir(root: &Path, log: &[u8]) -> Result<Vec<u8>, String> {
    let mut writer = ZipWriter::new(Cursor::new(Vec::<u8>::new()));
    let options = FileOptions::default().compression_method(CompressionMethod::Deflated);

    writer.start_file("export_log.txt", options).map_err(|e| e.to_string())?;
    writer.write_all(log).map_err(|e| e.to_string())?;

    fn walk(
        root: &Path,
        dir: &Path,
        writer: &mut ZipWriter<Cursor<Vec<u8>>>,
        options: FileOptions,
    ) -> Result<(), String> {
        let mut entries: Vec<PathBuf> = fs::read_dir(dir)
            .map_err(|e| format!("No pude leer {}: {e}", dir.display()))?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .collect();
        entries.sort();
        for entry in entries {
            if entry.is_dir() {
                walk(root, &entry, writer, options)?;
            } else if entry.is_file() {
                let rel = entry.strip_prefix(root).unwrap_or(&entry);
                let name = rel.to_string_lossy().replace('\\', "/");
                writer.start_file(name, options).map_err(|e| e.to_string())?;
                let mut f = fs::File::open(&entry).map_err(|e| format!("{}: {e}", entry.display()))?;
                let mut buf = Vec::new();
                f.read_to_end(&mut buf).map_err(|e| e.to_string())?;
                writer.write_all(&buf).map_err(|e| e.to_string())?;
            }
        }
        Ok(())
    }

    walk(root, root, &mut writer, options)?;
    let cursor = writer.finish().map_err(|e| e.to_string())?;
    Ok(cursor.into_inner())
}
