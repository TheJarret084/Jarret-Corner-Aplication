use std::collections::HashMap;
use std::io::{Cursor, Read};

use anyhow::{bail, Context, Result};
use image::RgbaImage;
use zip::ZipArchive;

use crate::image_util::{crop_godot_frame, normalize_godot_canvases, regroup_sequential_animations};
use crate::models::{GodotResource, PackResult};
use crate::spritesheet::{pack_groups, PackOptions};
use crate::util::{basename, load_rgba, strip_ext};

fn atlas_lookup<'a>(
    atlas_id: &str,
    single: Option<&'a RgbaImage>,
    images: &'a HashMap<String, RgbaImage>,
    ext_resources: &HashMap<String, String>,
) -> Option<&'a RgbaImage> {
    if let Some(image) = single {
        return Some(image);
    }

    let wanted = ext_resources
        .get(atlas_id)
        .cloned()
        .unwrap_or_else(|| basename(atlas_id));
    let wanted = wanted.to_ascii_lowercase();
    images
        .get(&wanted)
        .or_else(|| {
            // Si solo se subió una imagen, no hay ambigüedad aunque el .res
            // traiga un id interno que no coincida con el nombre del archivo.
            if images.len() == 1 {
                images.values().next()
            } else {
                None
            }
        })
}

fn build_godot_groups(
    parsed: GodotResource,
    single: Option<&RgbaImage>,
    images: &HashMap<String, RgbaImage>,
    progress: &mut dyn FnMut(u8, &str),
) -> Result<Vec<(String, Vec<RgbaImage>)>> {
    let ext_resources = parsed.ext_resources.clone();
    let animations = regroup_sequential_animations(parsed.animations);
    let mut groups = Vec::new();
    let total = animations.len().max(1);

    for (index, mut animation) in animations.into_iter().enumerate() {
        progress(
            15 + ((index as u32 * 10) / total as u32) as u8,
            &format!("Recortando {}", animation.name),
        );
        normalize_godot_canvases(&mut animation);
        let mut frames = Vec::with_capacity(animation.frames.len());
        for frame in &animation.frames {
            let source = atlas_lookup(&frame.atlas_id, single, images, &ext_resources)
                .ok_or_else(|| {
                    anyhow::anyhow!(
                        "No encontré la imagen para el atlas '{}' de la animación '{}'",
                        frame.atlas_id,
                        animation.name
                    )
                })?;
            frames.push(crop_godot_frame(source, frame));
        }
        if !frames.is_empty() {
            groups.push((animation.name, frames));
        }
    }

    if groups.is_empty() {
        bail!("No se pudo generar ninguna animación del SpriteFrames");
    }
    Ok(groups)
}

pub fn pack_single(
    image_bytes: &[u8],
    sprite_frames: &[u8],
    sprite_frames_filename: &str,
    options: &PackOptions,
    progress: &mut dyn FnMut(u8, &str),
) -> Result<PackResult> {
    progress(6, "Leyendo el SpriteFrames de Godot");
    let parsed = super::parse(sprite_frames, sprite_frames_filename)?;
    if parsed.used_atlas_ids.len() > 1 {
        bail!(
            "Este SpriteFrames usa {} imágenes distintas; usa el modo ZIP completo",
            parsed.used_atlas_ids.len()
        );
    }

    progress(11, "Leyendo la imagen del atlas");
    let image = load_rgba(image_bytes).context("No se pudo leer la imagen del spritesheet")?;
    let groups = build_godot_groups(parsed, Some(&image), &HashMap::new(), progress)?;
    let base = strip_ext(sprite_frames_filename);
    pack_groups(groups, options, format!("TJ-godot-{base}.zip"), progress)
}

pub fn pack_zip(
    zip_bytes: &[u8],
    zip_filename: &str,
    options: &PackOptions,
    progress: &mut dyn FnMut(u8, &str),
) -> Result<PackResult> {
    progress(5, "Leyendo el ZIP de Godot");
    let mut archive = ZipArchive::new(Cursor::new(zip_bytes))
        .context("El archivo subido no es un ZIP válido")?;
    let mut entries: Vec<(String, Vec<u8>)> = Vec::new();
    let total = archive.len().max(1);

    for index in 0..archive.len() {
        progress(
            6 + ((index as u32 * 12) / total as u32) as u8,
            "Leyendo los archivos del ZIP",
        );
        let mut entry = archive.by_index(index)?;
        if entry.is_dir() {
            continue;
        }
        let name = entry.name().to_string();
        let mut bytes = Vec::new();
        entry
            .read_to_end(&mut bytes)
            .with_context(|| format!("No se pudo leer {name} del ZIP"))?;
        entries.push((name, bytes));
    }

    let sprite_frames_entries = entries
        .iter()
        .filter(|(name, _)| {
            let lower = name.to_ascii_lowercase();
            lower.ends_with(".tres") || lower.ends_with(".res")
        })
        .collect::<Vec<_>>();
    if sprite_frames_entries.is_empty() {
        bail!("No hay ningún .tres o .res dentro del ZIP");
    }

    let mut image_entries: HashMap<String, Vec<u8>> = HashMap::new();
    for (name, bytes) in &entries {
        let lower = name.to_ascii_lowercase();
        if lower.ends_with(".png")
            || lower.ends_with(".jpg")
            || lower.ends_with(".jpeg")
            || lower.ends_with(".webp")
        {
            image_entries
                .entry(basename(name).to_ascii_lowercase())
                .or_insert_with(|| bytes.clone());
        }
    }

    let mut last_error = None;
    for (sprite_frames_name, sprite_frames_bytes) in sprite_frames_entries {
        progress(20, "Leyendo el SpriteFrames del ZIP");
        let parsed = match super::parse(sprite_frames_bytes, sprite_frames_name) {
            Ok(parsed) => parsed,
            Err(err) => {
                last_error = Some(err);
                continue;
            }
        };

        let mut images: HashMap<String, RgbaImage> = HashMap::new();
        let mut missing = Vec::new();
        for atlas_id in &parsed.used_atlas_ids {
            let filename = parsed
                .ext_resources
                .get(atlas_id)
                .cloned()
                .unwrap_or_else(|| basename(atlas_id));
            let key = filename.to_ascii_lowercase();
            if images.contains_key(&key) {
                continue;
            }
            let Some(bytes) = image_entries.get(&key) else {
                missing.push(filename);
                continue;
            };
            match load_rgba(bytes) {
                Ok(image) => {
                    images.insert(key, image);
                }
                Err(err) => {
                    last_error = Some(err.context(format!("Imagen inválida: {filename}")));
                }
            }
        }

        if !missing.is_empty() {
            last_error = Some(anyhow::anyhow!(
                "Faltan imágenes en el ZIP: {}",
                missing.join(", ")
            ));
            continue;
        }

        match build_godot_groups(parsed, None, &images, progress) {
            Ok(groups) => {
                let base = strip_ext(zip_filename);
                return pack_groups(groups, options, format!("TJ-godot-{base}.zip"), progress);
            }
            Err(err) => last_error = Some(err),
        }
    }

    Err(last_error.unwrap_or_else(|| anyhow::anyhow!("No reconocí ningún SpriteFrames en el ZIP")))
}
