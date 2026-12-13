//! Fachada de alto nivel para la app. Traduce los tres modos de entrada del
//! frontend original a las funciones del núcleo y reporta progreso.

use crate::godot::pack as godot_pack;
use crate::models::{PackResult, Preview};
use crate::spritesheet::{pack_atlas_files, pack_zip_archive, PackOptions};

pub type Progress<'a> = &'a mut dyn FnMut(u8, &str);

/// Resultado listo para guardar como descarga.
#[derive(Debug, Clone)]
pub struct PackOutcome {
    pub zip: Vec<u8>,
    pub filename: String,
    pub previews: Vec<Preview>,
}

impl From<PackResult> for PackOutcome {
    fn from(value: PackResult) -> Self {
        Self {
            zip: value.zip,
            filename: value.filename,
            previews: value.previews,
        }
    }
}

fn options(scale: f32, remove_duplicates: bool) -> PackOptions {
    PackOptions {
        scale: scale.clamp(0.25, 1.0),
        remove_duplicates,
    }
}

fn map_err(err: anyhow::Error) -> String {
    format!("{err:#}")
}

/// Modo "ZIP de frames": el ZIP contiene PNG numerados por animación.
pub fn pack_frames_zip(
    zip_bytes: &[u8],
    zip_filename: &str,
    scale: f32,
    remove_duplicates: bool,
    progress: Progress<'_>,
) -> Result<PackOutcome, String> {
    progress(5, "Leyendo el ZIP de frames");
    let outcome = pack_zip_archive(
        zip_bytes,
        zip_filename,
        &options(scale, remove_duplicates),
        progress,
    )
    .map(PackOutcome::from)
    .map_err(map_err)?;
    progress(98, "Listo");
    Ok(outcome)
}

/// Modo "PNG + datos": recorta los frames del atlas y los agrupa por animación.
pub fn pack_atlas(
    image_bytes: &[u8],
    image_filename: &str,
    data: &[u8],
    data_filename: &str,
    scale: f32,
    remove_duplicates: bool,
    progress: Progress<'_>,
) -> Result<PackOutcome, String> {
    progress(5, "Leyendo la imagen del spritesheet");
    let outcome = pack_atlas_files(
        image_bytes,
        image_filename,
        data,
        data_filename,
        &options(scale, remove_duplicates),
        progress,
    )
    .map(PackOutcome::from)
    .map_err(map_err)?;
    progress(98, "Listo");
    Ok(outcome)
}

/// Modo Godot con un único `SpriteFrames` y su imagen.
pub fn pack_godot_single(
    image_bytes: &[u8],
    sprite_frames: &[u8],
    sprite_frames_filename: &str,
    scale: f32,
    remove_duplicates: bool,
    progress: Progress<'_>,
) -> Result<PackOutcome, String> {
    progress(5, "Leyendo el SpriteFrames de Godot");
    let outcome = godot_pack::pack_single(
        image_bytes,
        sprite_frames,
        sprite_frames_filename,
        &options(scale, remove_duplicates),
        progress,
    )
    .map(PackOutcome::from)
    .map_err(map_err)?;
    progress(98, "Listo");
    Ok(outcome)
}

/// Modo Godot con un ZIP que contiene el `.tres`/`.res` y sus atlas.
pub fn pack_godot_zip(
    zip_bytes: &[u8],
    zip_filename: &str,
    scale: f32,
    remove_duplicates: bool,
    progress: Progress<'_>,
) -> Result<PackOutcome, String> {
    progress(5, "Leyendo el ZIP de Godot");
    let outcome = godot_pack::pack_zip(
        zip_bytes,
        zip_filename,
        &options(scale, remove_duplicates),
        progress,
    )
    .map(PackOutcome::from)
    .map_err(map_err)?;
    progress(98, "Listo");
    Ok(outcome)
}
