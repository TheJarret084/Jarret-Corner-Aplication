use anyhow::{anyhow, Result};
use image::imageops::{self, FilterType};
use image::RgbaImage;
use regex::Regex;

use crate::models::{AtlasFrame, GodotAnimation, GodotFrame};
use crate::util::resize_rgba;

pub const MEM_LIMIT_BYTES: u64 = 268_435_456;
pub const MIN_SCALE: f32 = 0.25;
pub const SCALE_STEP: f32 = 0.05;

/// Copia píxeles recortando lo que quede fuera del lienzo destino.
pub fn overlay_clamped(dest: &mut RgbaImage, src: &RgbaImage, x: i64, y: i64) {
    let dest_w = dest.width() as i64;
    let dest_h = dest.height() as i64;
    for sy in 0..src.height() {
        let dy = y + sy as i64;
        if dy < 0 || dy >= dest_h {
            continue;
        }
        for sx in 0..src.width() {
            let dx = x + sx as i64;
            if dx < 0 || dx >= dest_w {
                continue;
            }
            let pixel = *src.get_pixel(sx, sy);
            dest.put_pixel(dx as u32, dy as u32, pixel);
        }
    }
}

/// Recorta una región de la imagen fuente y la coloca en el lienzo final
/// respetando el margen (trim) del AtlasTexture de Godot.
pub fn crop_godot_frame(source: &RgbaImage, frame: &GodotFrame) -> RgbaImage {
    let mut out = RgbaImage::new(frame.source_w.max(1), frame.source_h.max(1));
    let region = frame.region;
    if region.w <= 0 || region.h <= 0 {
        return out;
    }

    let src_x0 = region.x.max(0);
    let src_y0 = region.y.max(0);
    let src_x1 = (region.x + region.w).min(source.width() as i32);
    let src_y1 = (region.y + region.h).min(source.height() as i32);
    if src_x1 <= src_x0 || src_y1 <= src_y0 {
        return out;
    }

    let crop = imageops::crop_imm(
        source,
        src_x0 as u32,
        src_y0 as u32,
        (src_x1 - src_x0) as u32,
        (src_y1 - src_y0) as u32,
    )
    .to_image();

    let dest_x = frame.margin.x + (src_x0 - region.x);
    let dest_y = frame.margin.y + (src_y0 - region.y);
    overlay_clamped(&mut out, &crop, dest_x as i64, dest_y as i64);
    out
}

/// Recorta un frame de atlas y aplica rotación / offset / tamaño final,
/// replicando lo que hace `_cutFrame` en core.js.
pub fn cut_atlas_frame(source: &RgbaImage, frame: &AtlasFrame) -> RgbaImage {
    let canvas_w = frame.source_w.max(1) as u32;
    let canvas_h = frame.source_h.max(1) as u32;
    let mut out = RgbaImage::new(canvas_w, canvas_h);

    let src_x0 = frame.x.max(0);
    let src_y0 = frame.y.max(0);
    let src_x1 = (frame.x + frame.src_w).min(source.width() as i32);
    let src_y1 = (frame.y + frame.src_h).min(source.height() as i32);
    if src_x1 <= src_x0 || src_y1 <= src_y0 {
        return out;
    }

    let mut crop = imageops::crop_imm(
        source,
        src_x0 as u32,
        src_y0 as u32,
        (src_x1 - src_x0) as u32,
        (src_y1 - src_y0) as u32,
    )
    .to_image();

    if frame.rotated {
        crop = if frame.inverse_rotation {
            imageops::rotate90(&crop)
        } else {
            imageops::rotate270(&crop)
        };
    }

    let dest_w = frame.sprite_w.max(1) as u32;
    let dest_h = frame.sprite_h.max(1) as u32;
    if crop.width() != dest_w || crop.height() != dest_h {
        crop = resize_rgba(&crop, dest_w, dest_h);
    }

    let dest_x = frame.sprite_x + (src_x0 - frame.x);
    let dest_y = frame.sprite_y + (src_y0 - frame.y);
    overlay_clamped(&mut out, &crop, dest_x as i64, dest_y as i64);
    out
}

/// Construye una cinta horizontal con todos los frames centrados en celdas
/// del mismo tamaño. Devuelve la imagen y la escala realmente usada.
pub fn build_strip(frames: &[RgbaImage], scale: f32, auto_scale: bool) -> Result<(RgbaImage, f32)> {
    if frames.is_empty() {
        return Err(anyhow!("No hay frames para construir la cinta"));
    }

    let cell_w = frames.iter().map(|f| f.width()).max().unwrap_or(1);
    let cell_h = frames.iter().map(|f| f.height()).max().unwrap_or(1);
    let count = frames.len() as u32;
    let mut used_scale = scale.clamp(MIN_SCALE, 1.0);

    let scaled_size = |s: f32| -> (u32, u32) {
        let out_w = (cell_w as f64 * count as f64 * s as f64).round() as u32;
        let out_h = (cell_h as f64 * s as f64).round() as u32;
        (out_w.max(1), out_h.max(1))
    };

    if auto_scale {
        loop {
            let (out_w, out_h) = scaled_size(used_scale);
            if out_w as u64 * out_h as u64 * 4 <= MEM_LIMIT_BYTES || used_scale <= MIN_SCALE {
                break;
            }
            used_scale = (used_scale - SCALE_STEP).max(MIN_SCALE);
        }
        let (out_w, out_h) = scaled_size(used_scale);
        if out_w as u64 * out_h as u64 * 4 > MEM_LIMIT_BYTES {
            return Err(anyhow!(
                "La cinta es demasiado grande incluso al mínimo de escala"
            ));
        }
    }

    let (out_w, out_h) = scaled_size(used_scale);
    let cell_ws = (cell_w as f64 * used_scale as f64).round().max(1.0) as u32;
    let cell_hs = (cell_h as f64 * used_scale as f64).round().max(1.0) as u32;
    let mut out = RgbaImage::new(out_w, out_h);

    for (index, frame) in frames.iter().enumerate() {
        let draw_w = ((frame.width() as f64 * used_scale as f64).round() as u32).max(1);
        let draw_h = ((frame.height() as f64 * used_scale as f64).round() as u32).max(1);
        let resized = if draw_w != frame.width() || draw_h != frame.height() {
            imageops::resize(frame, draw_w, draw_h, FilterType::Lanczos3)
        } else {
            frame.clone()
        };
        let offset_x = cell_ws.saturating_sub(draw_w) / 2;
        let offset_y = cell_hs.saturating_sub(draw_h) / 2;
        let base_x = index as u32 * cell_ws;
        overlay_clamped(
            &mut out,
            &resized,
            (base_x + offset_x) as i64,
            offset_y as i64,
        );
    }

    Ok((out, used_scale))
}

/// Calcula el lienzo común de una animación de Godot.
pub fn normalize_godot_canvases(animation: &mut GodotAnimation) {
    let mut width = 0i32;
    let mut height = 0i32;
    for frame in &animation.frames {
        width = width.max(frame.region.w + frame.margin.x + frame.margin.w);
        height = height.max(frame.region.h + frame.margin.y + frame.margin.h);
    }
    let width = width.max(1) as u32;
    let height = height.max(1) as u32;
    for frame in &mut animation.frames {
        frame.source_w = width;
        frame.source_h = height;
    }
}

fn parse_sequence_name(name: &str) -> Option<(String, Vec<i64>)> {
    let re = Regex::new(r"^(.*?)-(\d+(?:-\d+)*)\s*$").ok()?;
    let caps = re.captures(name)?;
    let prefix = caps.get(1).map(|m| m.as_str().trim()).unwrap_or("");
    let prefix = if prefix.is_empty() { "sequence" } else { prefix };
    let key = caps
        .get(2)?
        .as_str()
        .split('-')
        .filter_map(|part| part.parse::<i64>().ok())
        .collect::<Vec<_>>();
    Some((prefix.to_string(), key))
}

fn compare_sequence_keys(a: &[i64], b: &[i64]) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    for (left, right) in a.iter().zip(b.iter()) {
        match left.cmp(right) {
            Ordering::Equal => {}
            other => return other,
        }
    }
    a.len().cmp(&b.len())
}

/// Fusiona animaciones con nombres tipo "cutscene-1", "cutscene-2"... en una
/// sola cinta, en orden numérico natural. Es el mismo comportamiento que
/// `regroupSequentialAnimations` de godot-input.js.
pub fn regroup_sequential_animations(animations: Vec<GodotAnimation>) -> Vec<GodotAnimation> {
    let mut groups: Vec<(String, Vec<(Vec<i64>, GodotAnimation)>)> = Vec::new();
    let mut standalone: Vec<GodotAnimation> = Vec::new();

    for animation in animations {
        match parse_sequence_name(&animation.name) {
            Some((prefix, key)) => {
                if let Some((_, list)) = groups.iter_mut().find(|(name, _)| *name == prefix) {
                    list.push((key, animation));
                } else {
                    groups.push((prefix, vec![(key, animation)]));
                }
            }
            None => standalone.push(animation),
        }
    }

    let mut result = Vec::new();
    for (prefix, mut list) in groups {
        if list.len() < 2 {
            result.push(list.remove(0).1);
            continue;
        }
        list.sort_by(|a, b| compare_sequence_keys(&a.0, &b.0));
        let merged_from = list.len();
        let mut frames = Vec::new();
        for (_, animation) in list {
            frames.extend(animation.frames);
        }
        result.push(GodotAnimation {
            name: prefix,
            frames,
            merged_from: Some(merged_from),
        });
    }
    result.extend(standalone);
    result
}
