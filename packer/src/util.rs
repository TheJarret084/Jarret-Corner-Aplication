use std::io::{Cursor, Write};

use anyhow::{Context, Result};
use image::codecs::png::PngEncoder;
use image::codecs::webp::WebPEncoder;
use image::imageops::FilterType;
use image::{ExtendedColorType, ImageEncoder, RgbaImage};
use zip::write::FileOptions;
use zip::{CompressionMethod, ZipWriter};

/// Devuelve el nombre de archivo sin rutas.
pub fn basename(path: &str) -> String {
    path.rsplit(['/', '\\'])
        .next()
        .unwrap_or(path)
        .trim()
        .to_string()
}

/// Quita la extensión al nombre de archivo (no a los directorios).
pub fn strip_ext(path: &str) -> String {
    let base = basename(path);
    match base.rsplit_once('.') {
        Some((name, _ext)) if !name.is_empty() => name.to_string(),
        _ => base,
    }
}

/// Quita la extensión de imagen y espacios sobrantes de un nombre de frame.
pub fn normalize_name(name: &str, fallback: &str) -> String {
    let mut value = name.trim().to_string();
    for ext in [".png", ".jpg", ".jpeg", ".webp"] {
        if value.to_ascii_lowercase().ends_with(ext) {
            let new_len = value.len() - ext.len();
            value.truncate(new_len);
            break;
        }
    }
    let value = value.trim().to_string();
    if value.is_empty() {
        fallback.to_string()
    } else {
        value
    }
}

/// Convierte un `RgbaImage` a PNG.
pub fn encode_png(image: &RgbaImage) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    PngEncoder::new(&mut out)
        .write_image(
            image.as_raw(),
            image.width(),
            image.height(),
            ExtendedColorType::Rgba8,
        )
        .context("No se pudo codificar el PNG")?;
    Ok(out)
}

/// Convierte un `RgbaImage` a WebP sin pérdida. Si el encoder falla,
/// devolvemos `None` para no romper la generación del ZIP.
pub fn encode_webp(image: &RgbaImage) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let encoder = WebPEncoder::new_lossless(&mut out);
    match encoder.write_image(
        image.as_raw(),
        image.width(),
        image.height(),
        ExtendedColorType::Rgba8,
    ) {
        Ok(()) => Some(out),
        Err(err) => {
            eprintln!("No se pudo codificar WebP: {err}");
            None
        }
    }
}

/// Carga una imagen desde bytes (PNG/JPEG/WebP) y la convierte a RGBA8.
pub fn load_rgba(bytes: &[u8]) -> Result<RgbaImage> {
    let image = image::load_from_memory(bytes).context("Formato de imagen no soportado")?;
    Ok(image.into_rgba8())
}

/// Redimensiona con el mismo tipo de filtro suave que usa el canvas del frontend.
pub fn resize_rgba(image: &RgbaImage, width: u32, height: u32) -> RgbaImage {
    image::imageops::resize(image, width.max(1), height.max(1), FilterType::Lanczos3)
}

/// Crea un ZIP con las entradas dadas.
pub fn build_zip(entries: &[(String, Vec<u8>)]) -> Result<Vec<u8>> {
    let cursor = Cursor::new(Vec::new());
    let mut writer = ZipWriter::new(cursor);
    let options = FileOptions::default().compression_method(CompressionMethod::Deflated);
    for (name, data) in entries {
        writer
            .start_file(name, options)
            .with_context(|| format!("No se pudo añadir {name} al ZIP"))?;
        writer
            .write_all(data)
            .with_context(|| format!("No se pudo escribir {name} en el ZIP"))?;
    }
    let cursor = writer.finish().context("No se pudo cerrar el ZIP")?;
    Ok(cursor.into_inner())
}

/// Compara dos imágenes RGBA pixel a pixel.
pub fn images_equal(a: &RgbaImage, b: &RgbaImage) -> bool {
    a.width() == b.width() && a.height() == b.height() && a.as_raw() == b.as_raw()
}

/// Elimina frames duplicados consecutivos, igual que el frontend.
pub fn remove_consecutive_duplicates(frames: Vec<RgbaImage>) -> Vec<RgbaImage> {
    let mut out: Vec<RgbaImage> = Vec::with_capacity(frames.len());
    for frame in frames {
        if out
            .last()
            .map(|previous| images_equal(previous, &frame))
            .unwrap_or(false)
        {
            continue;
        }
        out.push(frame);
    }
    out
}

/// Codifica un frame en PNG y, si se puede, en WebP.
pub fn add_image_entries(
    entries: &mut Vec<(String, Vec<u8>)>,
    name: &str,
    image: &RgbaImage,
) -> Result<()> {
    let png = encode_png(image).with_context(|| format!("No se pudo codificar {name}.png"))?;
    entries.push((format!("{name}.png"), png));
    if let Some(webp) = encode_webp(image) {
        entries.push((format!("{name}.webp"), webp));
    }
    Ok(())
}
