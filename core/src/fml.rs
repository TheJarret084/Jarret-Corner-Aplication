use image::{DynamicImage, GenericImageView, ImageBuffer, RgbaImage};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::io::{Cursor, Read, Write};
use zip::write::FileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

#[derive(Debug, Clone, Serialize)]
pub struct PackageInfo {
    pub kind: String, // "FML" | "FMP" | "UNKNOWN"
    pub entries: usize,
    pub png_count: usize,
    pub sprites: Vec<String>,
    pub has_music: bool,
    pub has_data: bool,
    pub total_png_bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct OptimizeResult {
    pub out_bytes: Vec<u8>,
    pub logs: Vec<String>,
    pub original_png_bytes: u64,
    pub optimized_png_bytes: u64,
    pub png_count: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct ConvertResult {
    pub out_bytes: Vec<u8>,
    pub logs: Vec<String>,
    pub out_kind: String,
}

fn lower(s: &str) -> String { s.to_lowercase() }

pub fn detect_kind(name: &str, archive: &mut ZipArchive<Cursor<&[u8]>>) -> String {
    let n = lower(name);
    if n.ends_with(".fml") { return "FML".into(); }
    if n.ends_with(".fmp") { return "FMP".into(); }
    // heuristic by contents
    let has_fml_manifest = archive.by_name("sprites/sprites.json").is_ok();
    if has_fml_manifest { return "FML".into(); }
    // FMP: sprites/<dir>/sprite.json
    for i in 0..archive.len() {
        if let Ok(f) = archive.by_index(i) {
            let name = f.name().to_string();
            if name.starts_with("sprites/") && name.ends_with("/sprite.json") {
                return "FMP".into();
            }
        }
    }
    "UNKNOWN".into()
}

pub fn inspect_package(bytes: &[u8], name: &str) -> Result<PackageInfo, String> {
    let mut archive = ZipArchive::new(Cursor::new(bytes)).map_err(|e| format!("No se pudo abrir el archivo: {e}"))?;
    let kind = detect_kind(name, &mut archive);
    let mut png_count = 0usize;
    let mut total_png_bytes: u64 = 0;
    let mut sprites: Vec<String> = Vec::new();
    let mut has_music = false;
    let mut has_data = false;

    // gather
    let mut archive = ZipArchive::new(Cursor::new(bytes)).map_err(|e| format!("No se pudo abrir: {e}"))?;
    let entries = archive.len();
    for i in 0..archive.len() {
        let f = archive.by_index(i).map_err(|e| format!("Error leyendo entrada: {e}"))?;
        let n = f.name().to_string();
        if n.ends_with('/') { continue; }
        let ln = lower(&n);
        if ln.ends_with(".png") { png_count += 1; total_png_bytes += f.size(); }
        if ln == "music.ogg" || ln.ends_with("/music.ogg") { has_music = true; }
        if ln == "data.json" { has_data = true; }
    }

    // sprite names
    if kind == "FML" {
        let mut archive2 = ZipArchive::new(Cursor::new(bytes)).map_err(|e| format!("No se pudo abrir: {e}"))?;
        let mut s = String::new();
        if let Ok(mut f) = archive2.by_name("sprites/sprites.json") {
            f.read_to_string(&mut s).ok();
        }
        if !s.is_empty() {
            if let Ok(v) = serde_json::from_str::<Value>(&s) {
                if let Some(obj) = v.get("sprites").and_then(|x| x.as_object()) {
                    sprites = obj.keys().cloned().collect();
                }
            }
        }
    } else if kind == "FMP" {
        let mut archive2 = ZipArchive::new(Cursor::new(bytes)).map_err(|e| format!("No se pudo abrir: {e}"))?;
        for i in 0..archive2.len() {
            let name_opt = match archive2.by_index(i) {
                Ok(f) => Some(f.name().to_string()),
                Err(_) => None,
            };
            if let Some(n) = name_opt {
                if n.starts_with("sprites/") && n.ends_with("/sprite.json") {
                    let parts: Vec<&str> = n.split('/').collect();
                    if parts.len() == 3 { sprites.push(parts[1].to_string()); }
                }
            }
        }
        sprites.sort();
        sprites.dedup();
    }

    Ok(PackageInfo { kind, entries, png_count, sprites, has_music, has_data, total_png_bytes })
}

fn read_entry(archive: &mut ZipArchive<Cursor<&[u8]>>, name: &str) -> Result<Vec<u8>, String> {
    let mut f = archive.by_name(name).map_err(|e| format!("No se pudo leer {name}: {e}"))?;
    let mut buf = Vec::new();
    f.read_to_end(&mut buf).map_err(|e| format!("No se pudo leer bytes de {name}: {e}"))?;
    Ok(buf)
}

fn write_all_entries_except_pngs(
    src_bytes: &[u8],
    writer: &mut ZipWriter<Cursor<Vec<u8>>>,
    options: FileOptions,
    png_replacements: &BTreeMap<String, Vec<u8>>,
    logs: &mut Vec<String>,
    progress: &mut dyn FnMut(u8, &str),
) -> Result<(u64, u64, usize), String> {
    let mut archive = ZipArchive::new(Cursor::new(src_bytes)).map_err(|e| format!("No se pudo abrir: {e}"))?;
    let mut original_png_bytes: u64 = 0;
    let mut optimized_png_bytes: u64 = 0;
    let mut png_count: usize = 0;
    // pre-scan PNG count for progress
    let total_pngs: usize = {
        let mut a = ZipArchive::new(Cursor::new(src_bytes)).map_err(|e| format!("No se pudo abrir: {e}"))?;
        let mut n = 0usize;
        for i in 0..a.len() {
            if let Ok(f) = a.by_index(i) {
                if !f.is_dir() && lower(f.name()).ends_with(".png") { n += 1; }
            }
        }
        n.max(1)
    };
    for i in 0..archive.len() {
        let mut file = archive.by_index(i).map_err(|e| format!("Error leyendo entrada: {e}"))?;
        if file.is_dir() { continue; }
        let name = file.name().to_string();
        let mut data = Vec::new();
        file.read_to_end(&mut data).map_err(|e| format!("No se pudo leer {name}: {e}"))?;

        let out_data = if lower(&name).ends_with(".png") {
            png_count += 1;
            progress(((png_count * 95 / total_pngs) as u8).min(95), &format!("Optimizando {name}"));
            original_png_bytes += data.len() as u64;
            if let Some(rep) = png_replacements.get(&name) {
                optimized_png_bytes += rep.len() as u64;
                logs.push(format!("Optimizado: {name} ({} -> {} bytes)", data.len(), rep.len()));
                rep.clone()
            } else {
                // try to recompress
                match recompress_png(&data) {
                    Ok(rep) => {
                        optimized_png_bytes += rep.len() as u64;
                        logs.push(format!("Optimizado: {name} ({} -> {} bytes)", data.len(), rep.len()));
                        rep
                    }
                    Err(e) => {
                        optimized_png_bytes += data.len() as u64;
                        logs.push(format!("Sin cambios (no se pudo optimizar {name}): {e}"));
                        data
                    }
                }
            }
        } else {
            data
        };

        writer.start_file(&name, options).map_err(|e| format!("No se pudo escribir {name}: {e}"))?;
        writer.write_all(&out_data).map_err(|e| format!("No se pudo escribir datos de {name}: {e}"))?;
    }
    Ok((original_png_bytes, optimized_png_bytes, png_count))
}

fn recompress_png(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let img = image::load_from_memory_with_format(bytes, image::ImageFormat::Png)
        .map_err(|e| format!("png decode: {e}"))?;
    let mut out: Vec<u8> = Vec::new();
    // encode as png (default compression)
    let mut cursor = Cursor::new(&mut out);
    img.write_to(&mut cursor, image::ImageFormat::Png)
        .map_err(|e| format!("png encode: {e}"))?;
    // Keep original if "optimized" is not smaller
    if out.len() < bytes.len() { Ok(out) } else { Ok(bytes.to_vec()) }
}

pub fn optimize_package(bytes: &[u8], name: &str) -> Result<OptimizeResult, String> {
    optimize_package_with(bytes, name, &mut |_, _| {})
}

pub fn optimize_package_with(
    bytes: &[u8],
    name: &str,
    progress: &mut dyn FnMut(u8, &str),
) -> Result<OptimizeResult, String> {
    let mut archive = ZipArchive::new(Cursor::new(bytes)).map_err(|e| format!("No se pudo abrir: {e}"))?;
    let kind = detect_kind(name, &mut archive);
    if kind != "FML" && kind != "FMP" {
        return Err("Solo se aceptan archivos .FML o .FMP.".to_string());
    }
    let mut writer = ZipWriter::new(Cursor::new(Vec::<u8>::new()));
    let options = FileOptions::default().compression_method(CompressionMethod::Deflated);
    let mut logs: Vec<String> = Vec::new();
    logs.push(format!("Tipo detectado: {kind}"));
    progress(1, "Iniciando optimización");

    let (original_png_bytes, optimized_png_bytes, png_count) =
        write_all_entries_except_pngs(bytes, &mut writer, options, &BTreeMap::new(), &mut logs, progress)?;
    progress(97, "Empaquetando archivo");

    let cursor = writer.finish().map_err(|e| format!("No se pudo finalizar: {e}"))?;
    let out_bytes = cursor.into_inner();
    logs.push(format!("Listo. PNGs: {png_count}. PNG bytes: {original_png_bytes} -> {optimized_png_bytes}"));

    Ok(OptimizeResult { out_bytes, logs, original_png_bytes, optimized_png_bytes, png_count })
}

#[derive(Debug, Deserialize)]
struct FmlAtlasPage { file: String, #[allow(dead_code)] width: u32, #[allow(dead_code)] height: u32 }
#[derive(Debug, Deserialize)]
struct FmlAtlas { pages: Vec<FmlAtlasPage> }
#[derive(Debug, Deserialize)]
struct FmlRegion { height: u32, page: usize, width: u32, x: u32, y: u32 }
#[derive(Debug, Deserialize)]
struct FmlFrameRef { region: Option<usize>, #[serde(default)] x: i64, #[serde(default)] y: i64 }
#[derive(Debug, Deserialize)]
struct FmlSpeed { mode: String, value: f64 }
#[derive(Debug, Deserialize)]
struct FmlOrigin { #[serde(default)] x: f64, #[serde(default)] y: f64 }
#[derive(Debug, Deserialize)]
struct FmlAnimation {
    #[serde(default = "default_filter")] filter: String,
    #[serde(rename = "frameHeight")] frame_height: u32,
    #[serde(rename = "frameWidth")] frame_width: u32,
    frames: Vec<FmlFrameRef>,
    #[serde(default = "default_true")] r#loop: bool,
    #[serde(default)] origin: Option<FmlOrigin>,
    #[serde(default = "default_one")] scale: f64,
    speed: FmlSpeed,
}
fn default_filter() -> String { "linear".into() }
fn default_true() -> bool { true }
fn default_one() -> f64 { 1.0 }
#[derive(Debug, Deserialize)]
struct FmlSprite { animations: Vec<FmlAnimation> }
#[derive(Debug, Deserialize)]
struct FmlManifest {
    atlas: FmlAtlas,
    regions: Vec<FmlRegion>,
    sprites: BTreeMap<String, FmlSprite>,
    #[serde(default)] format: Value,
    #[serde(default)] version: Value,
}

fn load_png_from_zip(archive: &mut ZipArchive<Cursor<&[u8]>>, path: &str) -> Result<RgbaImage, String> {
    let bytes = read_entry(archive, path)?;
    let img = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png)
        .map_err(|e| format!("No se pudo decodificar {path}: {e}"))?;
    Ok(img.to_rgba8())
}

fn encode_png(img: &RgbaImage) -> Result<Vec<u8>, String> {
    let mut out: Vec<u8> = Vec::new();
    let mut cursor = Cursor::new(&mut out);
    DynamicImage::ImageRgba8(img.clone()).write_to(&mut cursor, image::ImageFormat::Png)
        .map_err(|e| format!("No se pudo codificar PNG: {e}"))?;
    Ok(out)
}

pub fn fml_to_fmp(bytes: &[u8], name: &str) -> Result<ConvertResult, String> {
    fml_to_fmp_with(bytes, name, &mut |_, _| {})
}

pub fn fml_to_fmp_with(
    bytes: &[u8],
    name: &str,
    progress: &mut dyn FnMut(u8, &str),
) -> Result<ConvertResult, String> {
    progress(1, "Leyendo FML");
    let mut archive = ZipArchive::new(Cursor::new(bytes)).map_err(|e| format!("No se pudo abrir: {e}"))?;
    let kind = detect_kind(name, &mut archive);
    if kind != "FML" {
        // allow if it has sprites/sprites.json
        let mut a2 = ZipArchive::new(Cursor::new(bytes)).map_err(|e| format!("No se pudo abrir: {e}"))?;
        if a2.by_name("sprites/sprites.json").is_err() {
            return Err("El archivo no parece un FML válido (falta sprites/sprites.json).".into());
        }
    }

    let mut archive = ZipArchive::new(Cursor::new(bytes)).map_err(|e| format!("No se pudo abrir: {e}"))?;
    let manifest_bytes = read_entry(&mut archive, "sprites/sprites.json")?;
    let manifest: FmlManifest = serde_json::from_slice(&manifest_bytes).map_err(|e| format!("sprites/sprites.json inválido: {e}"))?;

    // load atlas pages
    let mut pages: Vec<RgbaImage> = Vec::new();
    let page_total = manifest.atlas.pages.len().max(1);
    for (pi, p) in manifest.atlas.pages.iter().enumerate() {
        progress((2 + (pi * 8 / page_total)) as u8, &format!("Leyendo página atlas {} de {}", pi + 1, page_total));
        let path = if p.file.starts_with("sprites/") { p.file.clone() } else { format!("sprites/{}", p.file) };
        let mut a2 = ZipArchive::new(Cursor::new(bytes)).map_err(|e| format!("No se pudo abrir: {e}"))?;
        let img = load_png_from_zip(&mut a2, &path)
            .or_else(|_| {
                let mut a3 = ZipArchive::new(Cursor::new(bytes)).map_err(|e| format!("No se pudo abrir: {e}"))?;
                load_png_from_zip(&mut a3, &p.file)
            })?;
        pages.push(img);
    }

    let mut out = ZipWriter::new(Cursor::new(Vec::<u8>::new()));
    let options = FileOptions::default().compression_method(CompressionMethod::Deflated);
    let mut logs: Vec<String> = Vec::new();
    logs.push(format!("FML detectado: {} sprites, {} regiones, {} páginas atlas.", manifest.sprites.len(), manifest.regions.len(), pages.len()));

    // copy non-sprite root files
    let mut archive2 = ZipArchive::new(Cursor::new(bytes)).map_err(|e| format!("No se pudo abrir: {e}"))?;
    for i in 0..archive2.len() {
        let mut file = archive2.by_index(i).map_err(|e| format!("Error leyendo entrada: {e}"))?;
        if file.is_dir() { continue; }
        let name_entry = file.name().to_string();
        // skip sprites/ content; we'll regenerate
        if name_entry.starts_with("sprites/") { continue; }
        let mut data = Vec::new();
        file.read_to_end(&mut data).map_err(|e| format!("No se pudo leer {name_entry}: {e}"))?;
        out.start_file(&name_entry, options).map_err(|e| format!("No se pudo escribir {name_entry}: {e}"))?;
        out.write_all(&data).map_err(|e| format!("No se pudo escribir {name_entry}: {e}"))?;
    }

    // convert sprites
    let total_sprites = manifest.sprites.len().max(1);
    let mut sprite_index: usize = 0;
    for (sprite_name, sprite) in &manifest.sprites {
        sprite_index += 1;
        progress(((sprite_index * 95 / total_sprites) as u8).min(95), &format!("Convirtiendo sprite {sprite_name}"));
        let mut data_entries: Vec<Value> = Vec::new();
        for (ai, anim) in sprite.animations.iter().enumerate() {
            let frame_count = anim.frames.len().max(1);
            let fw = anim.frame_width.max(1);
            let fh = anim.frame_height.max(1);
            let strip_w = fw.saturating_mul(frame_count as u32);
            let mut strip: RgbaImage = ImageBuffer::from_pixel(strip_w, fh, image::Rgba([0, 0, 0, 0]));

            for (fi, frame) in anim.frames.iter().enumerate() {
                let region_index = match frame.region {
                    Some(r) if r < manifest.regions.len() => r,
                    Some(r) => {
                        logs.push(format!("WARN: {sprite_name} anim {ai} frame {fi} región {r} fuera de rango"));
                        continue;
                    }
                    None => {
                        logs.push(format!("WARN: {sprite_name} anim {ai} frame {fi} región null (frame vacío)"));
                        continue;
                    }
                };
                let reg = &manifest.regions[region_index];
                if reg.page >= pages.len() {
                    logs.push(format!("WARN: {sprite_name} anim {ai} frame {fi} página fuera de rango"));
                    continue;
                }
                let page = &pages[reg.page];
                // copy region pixels into strip at (fi*fw + frame.x, frame.y)
                let cw = reg.width.min(page.width().saturating_sub(reg.x));
                let ch = reg.height.min(page.height().saturating_sub(reg.y));
                if cw > 0 && ch > 0 {
                    let src = image::imageops::crop_imm(page, reg.x, reg.y, cw, ch).to_image();
                    let dx = (fi as i64) * (fw as i64) + frame.x;
                    image::imageops::replace(&mut strip, &src, dx, frame.y);
                }
            }

            let png = encode_png(&strip)?;
            let file_name = format!("sprites/{sprite_name}/{ai}.png");
            out.start_file(&file_name, options).map_err(|e| format!("No se pudo escribir {file_name}: {e}"))?;
            out.write_all(&png).map_err(|e| format!("No se pudo escribir {file_name}: {e}"))?;

            let origin = anim.origin.as_ref().map(|o| (o.x, o.y)).unwrap_or((0.0, 0.0));
            let (spd_fps, spd) = if anim.speed.mode == "fps" { (true, anim.speed.value) } else { (false, anim.speed.value) };
            let bilinear = anim.filter != "nearest";
            let entry = serde_json::json!({
                "offset": {"x": origin.0, "y": origin.1},
                "num": frame_count as f64,
                "spd": spd,
                "spd_fps": spd_fps,
                "scale": anim.scale,
                "bilinear": bilinear,
                "loop": anim.r#loop
            });
            data_entries.push(entry);
        }

        let sprite_json = serde_json::json!({
            "type": 0.0,
            "data": data_entries
        });
        let sj_name = format!("sprites/{sprite_name}/sprite.json");
        let sj_bytes = serde_json::to_vec_pretty(&sprite_json).map_err(|e| format!("json: {e}"))?;
        out.start_file(&sj_name, options).map_err(|e| format!("No se pudo escribir {sj_name}: {e}"))?;
        out.write_all(&sj_bytes).map_err(|e| format!("No se pudo escribir {sj_name}: {e}"))?;
        logs.push(format!("Convertido sprite: {sprite_name} ({} animaciones)", sprite.animations.len()));
    }

    let cursor = out.finish().map_err(|e| format!("No se pudo finalizar: {e}"))?;
    logs.push("Conversión FML -> FMP completada.".into());
    Ok(ConvertResult { out_bytes: cursor.into_inner(), logs, out_kind: "FMP".into() })
}

#[derive(Debug, Deserialize)]
struct FmpAnimData {
    offset: Option<FmpOffset>,
    num: Option<Value>, // can be number or string
    #[serde(default = "default_one")] spd: f64,
    #[serde(default)] spd_fps: bool,
    #[serde(default = "default_one")] scale: f64,
    #[serde(default = "default_true")] bilinear: bool,
    #[serde(default = "default_true")] r#loop: bool,
}
#[derive(Debug, Deserialize)]
struct FmpOffset { #[serde(default)] x: f64, #[serde(default)] y: f64 }
#[derive(Debug, Deserialize)]
struct FmpSpriteJson {
    #[serde(default)] r#type: Value,
    #[serde(default)] data: Vec<FmpAnimData>,
}

fn parse_num(v: &Option<Value>) -> usize {
    match v {
        Some(Value::Number(n)) => n.as_f64().unwrap_or(1.0).max(1.0).round() as usize,
        Some(Value::String(s)) => s.parse::<f64>().unwrap_or(1.0).max(1.0).round() as usize,
        _ => 1,
    }
}

#[derive(Clone)]
struct PackRect { w: u32, h: u32, sprite: String, anim: usize, frame: usize, img: RgbaImage }

struct ShelfPacker {
    max_w: u32,
    max_h: u32,
    pages: Vec<RgbaImage>,
    // current shelf state per page
    shelf_y: Vec<u32>,
    shelf_h: Vec<u32>,
    shelf_x: Vec<u32>,
}

impl ShelfPacker {
    fn new(max_w: u32, max_h: u32) -> Self { Self { max_w, max_h, pages: Vec::new(), shelf_y: Vec::new(), shelf_h: Vec::new(), shelf_x: Vec::new() } }
    fn new_page(&mut self) -> usize {
        self.pages.push(ImageBuffer::from_pixel(self.max_w, self.max_h, image::Rgba([0,0,0,0])));
        self.shelf_y.push(0);
        self.shelf_h.push(0);
        self.shelf_x.push(0);
        self.pages.len() - 1
    }
    fn place(&mut self, w: u32, h: u32) -> (usize, u32, u32) {
        if w > self.max_w || h > self.max_h {
            // oversize: create dedicated page
            let idx = self.pages.len();
            self.pages.push(ImageBuffer::from_pixel(w, h, image::Rgba([0,0,0,0])));
            self.shelf_y.push(h); self.shelf_h.push(0); self.shelf_x.push(0);
            return (idx, 0, 0);
        }
        for p in 0..self.pages.len() {
            // try current shelf
            if self.shelf_x[p] + w <= self.max_w && self.shelf_y[p] + h.max(self.shelf_h[p]) <= self.max_h {
                let x = self.shelf_x[p];
                let y = self.shelf_y[p];
                self.shelf_x[p] += w;
                if h > self.shelf_h[p] { self.shelf_h[p] = h; }
                return (p, x, y);
            }
            // try new shelf on same page
            let new_y = self.shelf_y[p] + self.shelf_h[p];
            if w <= self.max_w && new_y + h <= self.max_h {
                self.shelf_y[p] = new_y;
                self.shelf_h[p] = h;
                self.shelf_x[p] = w;
                return (p, 0, new_y);
            }
        }
        let p = self.new_page();
        self.shelf_x[p] = w;
        self.shelf_h[p] = h;
        (p, 0, 0)
    }
}

pub fn fmp_to_fml(bytes: &[u8], name: &str) -> Result<ConvertResult, String> {
    fmp_to_fml_with(bytes, name, &mut |_, _| {})
}

pub fn fmp_to_fml_with(
    bytes: &[u8],
    name: &str,
    progress: &mut dyn FnMut(u8, &str),
) -> Result<ConvertResult, String> {
    progress(1, "Leyendo FMP");
    let mut archive = ZipArchive::new(Cursor::new(bytes)).map_err(|e| format!("No se pudo abrir: {e}"))?;
    let kind = detect_kind(name, &mut archive);
    if kind != "FMP" {
        // heuristic: must have sprites/*/sprite.json
        let mut a2 = ZipArchive::new(Cursor::new(bytes)).map_err(|e| format!("No se pudo abrir: {e}"))?;
        let mut found = false;
        for i in 0..a2.len() {
            if let Ok(f) = a2.by_index(i) { if f.name().ends_with("/sprite.json") && f.name().starts_with("sprites/") { found = true; break; } }
        }
        if !found { return Err("El archivo no parece un FMP válido (faltan sprites/*/sprite.json).".into()); }
    }

    // collect sprite folders
    let mut sprite_names: Vec<String> = Vec::new();
    {
        let mut a = ZipArchive::new(Cursor::new(bytes)).map_err(|e| format!("No se pudo abrir: {e}"))?;
        for i in 0..a.len() {
            if let Ok(f) = a.by_index(i) {
                let n = f.name().to_string();
                if n.starts_with("sprites/") && n.ends_with("/sprite.json") {
                    let parts: Vec<&str> = n.split('/').collect();
                    if parts.len() == 3 { sprite_names.push(parts[1].to_string()); }
                }
            }
        }
    }
    sprite_names.sort();
    sprite_names.dedup();
    if sprite_names.is_empty() { return Err("No se encontraron sprites en el FMP.".into()); }

    let mut logs: Vec<String> = Vec::new();
    logs.push(format!("FMP detectado: {} sprites.", sprite_names.len()));

    // Build frames list and sprite meta
    struct SpriteBuild {
        name: String,
        anims: Vec<FmpAnimData>,
        frames_per_anim: Vec<Vec<RgbaImage>>, // [anim][frame]
        frame_w: Vec<u32>,
        frame_h: Vec<u32>,
    }
    let mut builds: Vec<SpriteBuild> = Vec::new();
    let total_sprites = sprite_names.len().max(1);
    let mut sprite_index: usize = 0;

    for sname in &sprite_names {
        sprite_index += 1;
        progress(((sprite_index * 60 / total_sprites) as u8).min(60), &format!("Leyendo sprite {sname}"));
        let mut a = ZipArchive::new(Cursor::new(bytes)).map_err(|e| format!("No se pudo abrir: {e}"))?;
        let sj_path = format!("sprites/{sname}/sprite.json");
        let sj_bytes = read_entry(&mut a, &sj_path)?;
        let sj: FmpSpriteJson = serde_json::from_slice(&sj_bytes).map_err(|e| format!("{sj_path} inválido: {e}"))?;

        let mut frames_per_anim: Vec<Vec<RgbaImage>> = Vec::new();
        let mut frame_w: Vec<u32> = Vec::new();
        let mut frame_h: Vec<u32> = Vec::new();

        for (ai, anim) in sj.data.iter().enumerate() {
            let num = parse_num(&anim.num);
            let png_path = format!("sprites/{sname}/{ai}.png");
            let mut a2 = ZipArchive::new(Cursor::new(bytes)).map_err(|e| format!("No se pudo abrir: {e}"))?;
            let strip = load_png_from_zip(&mut a2, &png_path)
                .map_err(|e| format!("Sprite {sname} anim {ai}: {e}"))?;
            let fw = (strip.width() / (num as u32)).max(1);
            let fh = strip.height().max(1);
            let mut frames: Vec<RgbaImage> = Vec::new();
            for fi in 0..num {
                let x0 = (fi as u32) * fw;
                let w = fw.min(strip.width().saturating_sub(x0));
                let h = fh.min(strip.height());
                let frame = if w > 0 && h > 0 {
                    image::imageops::crop_imm(&strip, x0, 0, w, h).to_image()
                } else {
                    ImageBuffer::from_pixel(1, 1, image::Rgba([0, 0, 0, 0]))
                };
                frames.push(frame);
            }
            frame_w.push(fw);
            frame_h.push(fh);
            frames_per_anim.push(frames);
        }
        logs.push(format!("Leído sprite: {sname} ({} animaciones)", sj.data.len()));
        builds.push(SpriteBuild { name: sname.clone(), anims: sj.data, frames_per_anim, frame_w, frame_h });
    }

    // Pack all frames into atlas
    let mut packer = ShelfPacker::new(4096, 4096);
    // ensure at least one page
    packer.new_page();

    // We'll record region index per (sprite, anim, frame)
    #[derive(Clone)]
    struct RegionInfo { page: usize, x: u32, y: u32, width: u32, height: u32 }
    let mut regions: Vec<RegionInfo> = Vec::new();
    // map (s, a, f) -> region index
    let mut region_map: BTreeMap<(usize, usize, usize), usize> = BTreeMap::new();

    let total_builds = builds.len().max(1);
    let mut build_index: usize = 0;
    for (si, b) in builds.iter().enumerate() {
        build_index += 1;
        progress((60 + (build_index * 35 / total_builds)) as u8, &format!("Empaquetando {}", b.name));
        for (ai, frames) in b.frames_per_anim.iter().enumerate() {
            for (fi, frame) in frames.iter().enumerate() {
                let (p, x, y) = packer.place(frame.width(), frame.height());
                let page = &mut packer.pages[p];
                image::imageops::replace(page, frame, x as i64, y as i64);
                let rindex = regions.len();
                regions.push(RegionInfo { page: p, x, y, width: frame.width(), height: frame.height() });
                region_map.insert((si, ai, fi), rindex);
            }
        }
    }

    // Build FML manifest
    let mut sprites_map: BTreeMap<String, Value> = BTreeMap::new();
    for (si, b) in builds.iter().enumerate() {
        let mut animations: Vec<Value> = Vec::new();
        for (ai, anim) in b.anims.iter().enumerate() {
            let frame_count = b.frames_per_anim[ai].len();
            let mut frames_json: Vec<Value> = Vec::new();
            for fi in 0..frame_count {
                let rindex = region_map.get(&(si, ai, fi)).cloned().unwrap_or(0);
                frames_json.push(serde_json::json!({"region": rindex, "x": 0, "y": 0}));
            }
            let offset = anim.offset.as_ref();
            let origin = serde_json::json!({"x": offset.map(|o| o.x).unwrap_or(0.0), "y": offset.map(|o| o.y).unwrap_or(0.0)});
            let filter = if anim.bilinear { "linear" } else { "nearest" };
            let mode = if anim.spd_fps { "fps" } else { "bpm" };
            animations.push(serde_json::json!({
                "filter": filter,
                "frameHeight": b.frame_h[ai],
                "frameWidth": b.frame_w[ai],
                "frames": frames_json,
                "loop": anim.r#loop,
                "origin": origin,
                "scale": anim.scale,
                "speed": {"mode": mode, "value": anim.spd}
            }));
        }
        sprites_map.insert(b.name.clone(), serde_json::json!({"animations": animations}));
    }

    let mut pages_json: Vec<Value> = Vec::new();
    for (pi, page) in packer.pages.iter().enumerate() {
        pages_json.push(serde_json::json!({"file": format!("{pi}.png"), "height": page.height(), "width": page.width()}));
    }
    let regions_json: Vec<Value> = regions.iter().map(|r| serde_json::json!({"height": r.height, "page": r.page, "width": r.width, "x": r.x, "y": r.y})).collect();
    let manifest = serde_json::json!({
        "atlas": {"maxPageSize": 4096, "padding": 2, "pages": pages_json, "quality": 1},
        "format": "funkin-atlas-v1",
        "regions": regions_json,
        "sprites": sprites_map,
        "version": 1
    });

    // write out
    let mut out = ZipWriter::new(Cursor::new(Vec::<u8>::new()));
    let options = FileOptions::default().compression_method(CompressionMethod::Deflated);

    // copy non-sprite root files
    let mut a2 = ZipArchive::new(Cursor::new(bytes)).map_err(|e| format!("No se pudo abrir: {e}"))?;
    for i in 0..a2.len() {
        let mut file = a2.by_index(i).map_err(|e| format!("Error leyendo entrada: {e}"))?;
        if file.is_dir() { continue; }
        let name_entry = file.name().to_string();
        if name_entry.starts_with("sprites/") { continue; }
        let mut data = Vec::new();
        file.read_to_end(&mut data).map_err(|e| format!("No se pudo leer {name_entry}: {e}"))?;
        out.start_file(&name_entry, options).map_err(|e| format!("No se pudo escribir {name_entry}: {e}"))?;
        out.write_all(&data).map_err(|e| format!("No se pudo escribir {name_entry}: {e}"))?;
    }

    // write atlas pages
    for (pi, page) in packer.pages.iter().enumerate() {
        let png = encode_png(page)?;
        let fname = format!("sprites/{pi}.png");
        out.start_file(&fname, options).map_err(|e| format!("No se pudo escribir {fname}: {e}"))?;
        out.write_all(&png).map_err(|e| format!("No se pudo escribir {fname}: {e}"))?;
        logs.push(format!("Atlas página {pi}: {}x{}", page.width(), page.height()));
    }

    let manifest_bytes = serde_json::to_vec_pretty(&manifest).map_err(|e| format!("json: {e}"))?;
    out.start_file("sprites/sprites.json", options).map_err(|e| format!("No se pudo escribir sprites.json: {e}"))?;
    out.write_all(&manifest_bytes).map_err(|e| format!("No se pudo escribir sprites.json: {e}"))?;

    let cursor = out.finish().map_err(|e| format!("No se pudo finalizar: {e}"))?;
    logs.push("Conversión FMP -> FML completada.".into());
    Ok(ConvertResult { out_bytes: cursor.into_inner(), logs, out_kind: "FML".into() })
}
