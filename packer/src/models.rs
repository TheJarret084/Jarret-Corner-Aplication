use std::collections::HashMap;

use serde::Serialize;

/// Rectángulo entero, tal como lo usa Godot para `region` y `margin`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RectI {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl RectI {
    pub fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Self { x, y, w, h }
    }

    pub fn is_empty(self) -> bool {
        self.w <= 0 || self.h <= 0
    }
}

/// Un frame de un `SpriteFrames` de Godot.
#[derive(Debug, Clone)]
pub struct GodotFrame {
    pub region: RectI,
    pub margin: RectI,
    pub atlas_id: String,
    /// Lienzo final del frame. Se calcula con `normalize_canvases`.
    pub source_w: u32,
    pub source_h: u32,
}

impl GodotFrame {
    pub fn new(region: RectI, margin: RectI, atlas_id: String) -> Self {
        let source_w = (region.w + margin.x + margin.w).max(1) as u32;
        let source_h = (region.h + margin.y + margin.h).max(1) as u32;
        Self {
            region,
            margin,
            atlas_id,
            source_w,
            source_h,
        }
    }
}

/// Una animación de Godot. `merged_from` se usa solo para depuración.
#[derive(Debug, Clone)]
pub struct GodotAnimation {
    pub name: String,
    pub frames: Vec<GodotFrame>,
    pub merged_from: Option<usize>,
}

/// Resultado de parsear un `.tres` o `.res` de tipo SpriteFrames.
#[derive(Debug, Clone)]
pub struct GodotResource {
    pub animations: Vec<GodotAnimation>,
    /// id de atlas -> basename de la imagen.
    pub ext_resources: HashMap<String, String>,
    /// ids de atlas realmente usados, en orden de aparición.
    pub used_atlas_ids: Vec<String>,
}

/// Un frame de un atlas de spritesheet (Sparrow, JSON, plist, Spine...).
#[derive(Debug, Clone)]
pub struct AtlasFrame {
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub src_w: i32,
    pub src_h: i32,
    pub sprite_x: i32,
    pub sprite_y: i32,
    pub sprite_w: i32,
    pub sprite_h: i32,
    pub source_w: i32,
    pub source_h: i32,
    pub rotated: bool,
    pub inverse_rotation: bool,
}

/// Resultado de parsear un archivo de datos de atlas.
#[derive(Debug, Clone)]
pub struct Atlas {
    pub kind: String,
    pub frames: Vec<AtlasFrame>,
}

/// Datos que el frontend usa para dibujar las previsualizaciones.
#[derive(Debug, Clone, Serialize)]
pub struct Preview {
    pub name: String,
    pub frames: usize,
    pub width: u32,
    pub height: u32,
}

/// Resultado interno de un trabajo de empaquetado.
#[derive(Debug, Clone)]
pub struct PackResult {
    pub zip: Vec<u8>,
    pub filename: String,
    pub previews: Vec<Preview>,
}
