use std::collections::{HashMap, HashSet};
use std::io::{Cursor, Read};
use std::sync::OnceLock;

use anyhow::{anyhow, bail, Context, Result};
use regex::Regex;
use serde_json::Value as JsonValue;
use zip::ZipArchive;

use crate::image_util::{build_strip, cut_atlas_frame};
use crate::models::{Atlas, AtlasFrame, PackResult, Preview};
use crate::util::{
    add_image_entries, basename, build_zip, load_rgba, normalize_name,
    remove_consecutive_duplicates, strip_ext,
};

#[derive(Debug, Clone)]
pub struct PackOptions {
    pub scale: f32,
    pub remove_duplicates: bool,
}

impl Default for PackOptions {
    fn default() -> Self {
        Self {
            scale: 1.0,
            remove_duplicates: false,
        }
    }
}

fn number_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"-?\d+(?:\.\d+)?").unwrap())
}

fn attr_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r#"([A-Za-z_][A-Za-z0-9_:.-]*)\s*=\s*(?:"([^"]*)"|'([^']*)')"#).unwrap()
    })
}

fn trailing_digits_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^(.*?)(\d+)$").unwrap())
}

fn middle_digits_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^(.*[_.-])?(.+?)(\d+)([_.-].*)?$").unwrap())
}

fn any_digits_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\d+").unwrap())
}

fn sparrow_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?is)<SubTexture\b([^>]*)>").unwrap())
}

fn legacy_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?is)<sprite\b([^>]*)>").unwrap())
}

fn parse_attrs(input: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for caps in attr_re().captures_iter(input) {
        let key = caps.get(1).unwrap().as_str().to_ascii_lowercase();
        let value = caps
            .get(2)
            .or_else(|| caps.get(3))
            .map(|m| m.as_str().to_string())
            .unwrap_or_default();
        out.insert(key, value);
    }
    out
}

fn to_number(value: &str) -> Option<f64> {
    number_re()
        .find(value)
        .and_then(|m| m.as_str().parse::<f64>().ok())
}

fn to_int(value: &str, fallback: i32) -> i32 {
    to_number(value).map(|n| n.trunc() as i32).unwrap_or(fallback)
}

fn to_positive_int(value: &str, fallback: i32) -> i32 {
    let n = to_int(value, fallback);
    if n > 0 {
        n
    } else {
        fallback.max(1)
    }
}

fn parse_bool(value: Option<&String>) -> bool {
    match value {
        Some(value) => matches!(
            value.trim().to_ascii_lowercase().as_str(),
            "true" | "1" | "yes" | "y"
        ),
        None => false,
    }
}

fn parse_rotation(value: Option<&String>) -> bool {
    let Some(value) = value else {
        return false;
    };
    let value = value.trim().to_ascii_lowercase();
    if value == "cw" || value == "ccw" {
        return true;
    }
    match value.parse::<f64>() {
        Ok(number) => {
            let r = number.abs() % 360.0;
            r == 90.0 || r == 270.0
        }
        Err(_) => false,
    }
}

fn attr<'a>(attrs: &'a HashMap<String, String>, key: &str) -> Option<&'a String> {
    attrs.get(key)
}

fn resolve_source_rect(
    frame_w: i32,
    frame_h: i32,
    sprite_w: i32,
    sprite_h: i32,
    rotated: bool,
) -> (i32, i32) {
    if !rotated {
        return (frame_w, frame_h);
    }
    let direct = frame_w == sprite_w && frame_h == sprite_h;
    let swapped = frame_w == sprite_h && frame_h == sprite_w;
    if swapped && !direct {
        (frame_w, frame_h)
    } else {
        (frame_h, frame_w)
    }
}

#[allow(clippy::too_many_arguments)]
fn build_frame(
    name: String,
    x: i32,
    y: i32,
    frame_w: i32,
    frame_h: i32,
    sprite_x: i32,
    sprite_y: i32,
    sprite_w: i32,
    sprite_h: i32,
    source_w: i32,
    source_h: i32,
    rotated: bool,
    inverse_rotation: bool,
    src_w: i32,
    src_h: i32,
) -> AtlasFrame {
    let frame_w = frame_w.max(1);
    let frame_h = frame_h.max(1);
    let sprite_w = if sprite_w > 0 { sprite_w } else { frame_w };
    let sprite_h = if sprite_h > 0 { sprite_h } else { frame_h };

    let source_w = if source_w > 0 {
        source_w
    } else {
        sprite_w.max(sprite_x.saturating_add(sprite_w))
    };
    let source_h = if source_h > 0 {
        source_h
    } else {
        sprite_h.max(sprite_y.saturating_add(sprite_h))
    };
    let source_w = source_w
        .max(sprite_w)
        .max(sprite_x.saturating_add(sprite_w))
        .max(1);
    let source_h = source_h
        .max(sprite_h)
        .max(sprite_y.saturating_add(sprite_h))
        .max(1);

    let (resolved_w, resolved_h) =
        resolve_source_rect(frame_w, frame_h, sprite_w, sprite_h, rotated);
    let src_w = if src_w > 0 { src_w } else { resolved_w.max(1) };
    let src_h = if src_h > 0 { src_h } else { resolved_h.max(1) };

    AtlasFrame {
        name,
        x,
        y,
        src_w,
        src_h,
        sprite_x,
        sprite_y,
        sprite_w,
        sprite_h,
        source_w,
        source_h,
        rotated,
        inverse_rotation,
    }
}

fn text_from_bytes(data: &[u8]) -> String {
    let mut text = String::from_utf8_lossy(data).to_string();
    if let Some(stripped) = text.strip_prefix('\u{feff}') {
        text = stripped.to_string();
    }
    text
}

fn parse_sparrow(data: &[u8]) -> Option<Vec<AtlasFrame>> {
    let text = text_from_bytes(data);
    let mut frames = Vec::new();
    for (index, caps) in sparrow_re().captures_iter(&text).enumerate() {
        let attrs = parse_attrs(caps.get(1).map(|m| m.as_str()).unwrap_or(""));
        let local = index as i32;
        let name = normalize_name(
            attr(&attrs, "name")
                .map(|value| value.as_str())
                .unwrap_or(""),
            &format!("frame_{local}"),
        );
        let x = to_int(attr(&attrs, "x").map(|v| v.as_str()).unwrap_or(""), 0);
        let y = to_int(attr(&attrs, "y").map(|v| v.as_str()).unwrap_or(""), 0);
        let width = to_int(
            attr(&attrs, "width").map(|v| v.as_str()).unwrap_or(""),
            0,
        );
        let height = to_int(
            attr(&attrs, "height").map(|v| v.as_str()).unwrap_or(""),
            0,
        );
        if width <= 0 || height <= 0 {
            continue;
        }

        let rotated = parse_bool(attr(&attrs, "rotated"))
            || parse_rotation(attr(&attrs, "rotation"));
        let sprite_w = if rotated { height } else { width };
        let sprite_h = if rotated { width } else { height };
        let sprite_x = -to_int(attr(&attrs, "framex").map(|v| v.as_str()).unwrap_or(""), 0);
        let sprite_y = -to_int(attr(&attrs, "framey").map(|v| v.as_str()).unwrap_or(""), 0);
        let source_w = to_int(
            attr(&attrs, "framewidth").map(|v| v.as_str()).unwrap_or(""),
            sprite_w,
        );
        let source_h = to_int(
            attr(&attrs, "frameheight").map(|v| v.as_str()).unwrap_or(""),
            sprite_h,
        );

        frames.push(build_frame(
            name,
            x,
            y,
            width,
            height,
            sprite_x,
            sprite_y,
            sprite_w,
            sprite_h,
            source_w,
            source_h,
            rotated,
            false,
            width,
            height,
        ));
    }

    if frames.is_empty() {
        None
    } else {
        Some(frames)
    }
}

fn parse_legacy_xml(data: &[u8]) -> Option<Vec<AtlasFrame>> {
    let text = text_from_bytes(data);
    let mut frames = Vec::new();
    for (index, caps) in legacy_re().captures_iter(&text).enumerate() {
        let attrs = parse_attrs(caps.get(1).map(|m| m.as_str()).unwrap_or(""));
        let local = index as i32;
        let raw_name = attr(&attrs, "n")
            .or_else(|| attr(&attrs, "name"))
            .map(|value| value.as_str())
            .unwrap_or("");
        let name = normalize_name(raw_name, &format!("frame_{local}"));
        let x = to_int(attr(&attrs, "x").map(|v| v.as_str()).unwrap_or(""), 0);
        let y = to_int(attr(&attrs, "y").map(|v| v.as_str()).unwrap_or(""), 0);
        let width = to_int(
            attr(&attrs, "w")
                .or_else(|| attr(&attrs, "width"))
                .map(|v| v.as_str())
                .unwrap_or(""),
            0,
        );
        let height = to_int(
            attr(&attrs, "h")
                .or_else(|| attr(&attrs, "height"))
                .map(|v| v.as_str())
                .unwrap_or(""),
            0,
        );
        if width <= 0 || height <= 0 {
            continue;
        }

        let rotated = parse_bool(attr(&attrs, "rotated"))
            || parse_rotation(attr(&attrs, "rotation"))
            || attr(&attrs, "r")
                .map(|v| v.trim().eq_ignore_ascii_case("y"))
                .unwrap_or(false);
        let sprite_x = to_int(attr(&attrs, "ox").map(|v| v.as_str()).unwrap_or(""), 0);
        let sprite_y = to_int(attr(&attrs, "oy").map(|v| v.as_str()).unwrap_or(""), 0);
        let source_w = to_int(
            attr(&attrs, "ow").map(|v| v.as_str()).unwrap_or(""),
            width.max(sprite_x.saturating_add(width)),
        );
        let source_h = to_int(
            attr(&attrs, "oh").map(|v| v.as_str()).unwrap_or(""),
            height.max(sprite_y.saturating_add(height)),
        );

        frames.push(build_frame(
            name,
            x,
            y,
            width,
            height,
            sprite_x,
            sprite_y,
            width,
            height,
            source_w,
            source_h,
            rotated,
            false,
            width,
            height,
        ));
    }

    if frames.is_empty() {
        None
    } else {
        Some(frames)
    }
}

fn json_int(value: Option<&JsonValue>, fallback: i32) -> i32 {
    match value {
        Some(JsonValue::Number(number)) => number
            .as_i64()
            .map(|n| n as i32)
            .unwrap_or(fallback),
        Some(JsonValue::String(text)) => to_int(text, fallback),
        _ => fallback,
    }
}

fn json_number(value: Option<&JsonValue>) -> Option<f64> {
    match value {
        Some(JsonValue::Number(number)) => number.as_f64(),
        Some(JsonValue::String(text)) => to_number(text),
        _ => None,
    }
}

fn json_bool(value: Option<&JsonValue>) -> bool {
    match value {
        Some(JsonValue::Bool(value)) => *value,
        Some(JsonValue::String(value)) => matches!(
            value.trim().to_ascii_lowercase().as_str(),
            "true" | "1" | "yes" | "y"
        ),
        _ => false,
    }
}

fn json_rotation(value: Option<&JsonValue>) -> bool {
    match value {
        Some(JsonValue::String(value)) => {
            let value = value.trim().to_ascii_lowercase();
            if value == "cw" || value == "ccw" {
                return true;
            }
            match value.parse::<f64>() {
                Ok(number) => {
                    let r = number.abs() % 360.0;
                    r == 90.0 || r == 270.0
                }
                Err(_) => false,
            }
        }
        Some(JsonValue::Number(number)) => number
            .as_f64()
            .map(|number| {
                let r = number.abs() % 360.0;
                r == 90.0 || r == 270.0
            })
            .unwrap_or(false),
        _ => false,
    }
}

fn json_frame_from_item(
    name: &str,
    item: &JsonValue,
    fallback_index: usize,
) -> Option<AtlasFrame> {
    let frame = item.get("frame").unwrap_or(item);
    let width = json_int(frame.get("w").or_else(|| frame.get("width")), 0);
    let height = json_int(frame.get("h").or_else(|| frame.get("height")), 0);
    if width <= 0 || height <= 0 {
        return None;
    }

    let rotated = json_bool(item.get("rotated")) || json_rotation(item.get("rotation"));
    let sprite = item.get("spriteSourceSize");
    let source = item.get("sourceSize");
    let sprite_x = json_int(sprite.and_then(|value| value.get("x")), 0);
    let sprite_y = json_int(sprite.and_then(|value| value.get("y")), 0);
    let sprite_w = json_int(sprite.and_then(|value| value.get("w")), width);
    let sprite_h = json_int(sprite.and_then(|value| value.get("h")), height);
    let source_w = json_int(
        source.and_then(|value| value.get("w")),
        sprite_w.max(sprite_x.saturating_add(sprite_w)),
    );
    let source_h = json_int(
        source.and_then(|value| value.get("h")),
        sprite_h.max(sprite_y.saturating_add(sprite_h)),
    );

    Some(build_frame(
        normalize_name(name, &format!("frame_{fallback_index}")),
        json_int(frame.get("x"), 0),
        json_int(frame.get("y"), 0),
        width,
        height,
        sprite_x,
        sprite_y,
        sprite_w,
        sprite_h,
        source_w,
        source_h,
        rotated,
        false,
        0,
        0,
    ))
}

fn parse_json_hash(data: &[u8]) -> Option<Vec<AtlasFrame>> {
    let json: JsonValue = serde_json::from_slice(data).ok()?;
    let object = json.get("frames")?.as_object()?;
    let mut frames = Vec::new();
    for (index, (name, item)) in object.iter().enumerate() {
        if let Some(frame) = json_frame_from_item(name, item, index) {
            frames.push(frame);
        }
    }
    if frames.is_empty() {
        None
    } else {
        Some(frames)
    }
}

fn parse_json_array(data: &[u8]) -> Option<Vec<AtlasFrame>> {
    let json: JsonValue = serde_json::from_slice(data).ok()?;
    let array = json.get("frames")?.as_array()?;
    let mut frames = Vec::new();
    for (index, item) in array.iter().enumerate() {
        let name = item
            .get("filename")
            .or_else(|| item.get("name"))
            .and_then(|value| value.as_str())
            .unwrap_or("");
        if let Some(frame) = json_frame_from_item(name, item, index) {
            frames.push(frame);
        }
    }
    if frames.is_empty() {
        None
    } else {
        Some(frames)
    }
}

fn plist_int(value: Option<&plist::Value>, fallback: i32) -> i32 {
    match value {
        Some(plist::Value::Integer(value)) => value
            .as_signed()
            .map(|n| n as i32)
            .unwrap_or(fallback),
        Some(plist::Value::Real(value)) => *value as i32,
        Some(plist::Value::String(value)) => to_int(value, fallback),
        _ => fallback,
    }
}

fn parse_uikit_plist(data: &[u8]) -> Option<Vec<AtlasFrame>> {
    let value = plist::Value::from_reader(Cursor::new(data)).ok()?;
    let dict = value.as_dictionary()?;
    let frames_dict = dict.get("frames")?.as_dictionary()?;
    let mut frames = Vec::new();
    for (name, item) in frames_dict.iter() {
        let item = item.as_dictionary()?;
        let width = plist_int(item.get("w"), 0);
        let height = plist_int(item.get("h"), 0);
        if width <= 0 || height <= 0 {
            continue;
        }
        let sprite_x = plist_int(item.get("oX"), 0);
        let sprite_y = plist_int(item.get("oY"), 0);
        let source_w = plist_int(
            item.get("oW"),
            width.max(sprite_x.saturating_add(width)),
        );
        let source_h = plist_int(
            item.get("oH"),
            height.max(sprite_y.saturating_add(height)),
        );
        frames.push(build_frame(
            normalize_name(name, "frame"),
            plist_int(item.get("x"), 0),
            plist_int(item.get("y"), 0),
            width,
            height,
            sprite_x,
            sprite_y,
            width,
            height,
            source_w,
            source_h,
            false,
            false,
            0,
            0,
        ));
    }
    if frames.is_empty() {
        None
    } else {
        Some(frames)
    }
}

fn parse_spine(data: &[u8]) -> Option<Vec<AtlasFrame>> {
    let text = text_from_bytes(data).replace('\r', "");
    let lines: Vec<&str> = text.lines().collect();
    if lines.is_empty() {
        return None;
    }

    let mut start_index = 6usize.min(lines.len());
    for (index, line) in lines.iter().enumerate() {
        if line.trim().to_ascii_lowercase().starts_with("repeat:") {
            start_index = index + 1;
            break;
        }
    }

    #[derive(Default)]
    struct Region {
        name: String,
        rotated: bool,
        x: i32,
        y: i32,
        frame_w: i32,
        frame_h: i32,
        source_w: i32,
        source_h: i32,
        off_x: i32,
        off_y: i32,
    }

    let mut regions: Vec<Region> = Vec::new();
    let mut current: Option<Region> = None;

    let finalize = |current: &mut Option<Region>, regions: &mut Vec<Region>| {
        if let Some(region) = current.take() {
            if region.frame_w > 0 && region.frame_h > 0 {
                regions.push(region);
            }
        }
    };

    for line in lines.iter().skip(start_index) {
        if line.trim().is_empty() {
            continue;
        }
        let trimmed = line.trim();
        let is_top_level = line.chars().next().map(|c| !c.is_whitespace()).unwrap_or(false);
        if is_top_level && !trimmed.contains(':') {
            finalize(&mut current, &mut regions);
            current = Some(Region {
                name: trimmed.to_string(),
                ..Region::default()
            });
            continue;
        }

        let Some(region) = current.as_mut() else {
            continue;
        };
        let Some((key, value)) = trimmed.split_once(':') else {
            continue;
        };
        let key = key.trim().to_ascii_lowercase();
        let value = value.trim();
        let parts: Vec<&str> = value.split(',').map(str::trim).collect();
        match key.as_str() {
            "rotate" => {
                region.rotated = matches!(
                    value.to_ascii_lowercase().as_str(),
                    "true" | "1" | "yes" | "y" | "cw" | "ccw"
                ) || value
                    .parse::<f64>()
                    .map(|number| {
                        let r = number.abs() % 360.0;
                        r == 90.0 || r == 270.0
                    })
                    .unwrap_or(false);
            }
            "xy" => {
                if parts.len() >= 2 {
                    region.x = to_int(parts[0], region.x);
                    region.y = to_int(parts[1], region.y);
                }
            }
            "size" => {
                if parts.len() >= 2 {
                    region.frame_w = to_int(parts[0], region.frame_w);
                    region.frame_h = to_int(parts[1], region.frame_h);
                }
            }
            "orig" => {
                if parts.len() >= 2 {
                    region.source_w = to_int(parts[0], region.source_w);
                    region.source_h = to_int(parts[1], region.source_h);
                }
            }
            "offset" => {
                if parts.len() >= 2 {
                    region.off_x = to_int(parts[0], region.off_x);
                    region.off_y = to_int(parts[1], region.off_y);
                }
            }
            _ => {}
        }
    }
    finalize(&mut current, &mut regions);

    if regions.is_empty() {
        return None;
    }

    let frames = regions
        .into_iter()
        .map(|region| {
            build_frame(
                normalize_name(&region.name, "frame"),
                region.x,
                region.y,
                region.frame_w,
                region.frame_h,
                region.off_x,
                region.off_y,
                region.frame_w,
                region.frame_h,
                if region.source_w > 0 {
                    region.source_w
                } else {
                    region.frame_w
                },
                if region.source_h > 0 {
                    region.source_h
                } else {
                    region.frame_h
                },
                region.rotated,
                true,
                region.frame_w,
                region.frame_h,
            )
        })
        .collect::<Vec<_>>();

    if frames.is_empty() {
        None
    } else {
        Some(frames)
    }
}

fn extension(filename: &str) -> String {
    filename
        .rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase())
        .unwrap_or_default()
}

fn parser_order(filename: &str) -> Vec<&'static str> {
    match extension(filename).as_str() {
        "xml" => vec!["sparrow", "xml", "uikit"],
        "json" => vec!["jsonHash", "jsonArray"],
        "plist" => vec!["uikit", "sparrow", "xml"],
        "atlas" | "txt" | "fnt" => vec!["spine"],
        _ => vec!["sparrow", "jsonHash", "jsonArray", "uikit", "spine", "xml"],
    }
}

fn run_parser(kind: &str, data: &[u8]) -> Option<Vec<AtlasFrame>> {
    match kind {
        "sparrow" => parse_sparrow(data),
        "xml" => parse_legacy_xml(data),
        "jsonHash" => parse_json_hash(data),
        "jsonArray" => parse_json_array(data),
        "uikit" => parse_uikit_plist(data),
        "spine" => parse_spine(data),
        _ => None,
    }
}

pub fn parse_atlas(data: &[u8], filename: &str) -> Result<Atlas> {
    let mut tried = HashSet::new();
    let mut order = parser_order(filename);
    for extra in ["sparrow", "jsonHash", "jsonArray", "uikit", "spine", "xml"] {
        if !order.contains(&extra) {
            order.push(extra);
        }
    }

    for kind in order {
        if !tried.insert(kind) {
            continue;
        }
        if let Some(frames) = run_parser(kind, data) {
            return Ok(Atlas {
                kind: kind.to_string(),
                frames,
            });
        }
    }

    bail!("Formato de atlas no compatible. Usa Sparrow/XML/JSON/PLIST/ATLAS/FNT.")
}

fn trim_one_sep(value: &str) -> String {
    let mut out = value.to_string();
    if out.ends_with(['.', '_', '-']) {
        out.pop();
    }
    out.trim().to_string()
}

fn split_zip_frame_name(name: &str) -> (String, i64) {
    if let Some(caps) = trailing_digits_re().captures(name) {
        let base = trim_one_sep(caps.get(1).map(|m| m.as_str()).unwrap_or(""));
        let frame = caps
            .get(2)
            .and_then(|m| m.as_str().parse::<i64>().ok())
            .unwrap_or(0);
        (
            if base.is_empty() {
                "animation".to_string()
            } else {
                base
            },
            frame,
        )
    } else {
        let base = name.trim().to_string();
        (
            if base.is_empty() {
                "animation".to_string()
            } else {
                base
            },
            0,
        )
    }
}

fn split_atlas_frame_name(name: &str) -> (String, i64) {
    if let Some(caps) = trailing_digits_re().captures(name) {
        let base = trim_one_sep(caps.get(1).map(|m| m.as_str()).unwrap_or(""));
        let frame = caps
            .get(2)
            .and_then(|m| m.as_str().parse::<i64>().ok())
            .unwrap_or(0);
        return (
            if base.is_empty() {
                "animation".to_string()
            } else {
                base
            },
            frame,
        );
    }

    if let Some(caps) = middle_digits_re().captures(name) {
        let base = format!(
            "{}{}{}",
            caps.get(1).map(|m| m.as_str()).unwrap_or(""),
            caps.get(2).map(|m| m.as_str()).unwrap_or(""),
            caps.get(4).map(|m| m.as_str()).unwrap_or("")
        );
        let base = trim_one_sep(&base);
        let frame = caps
            .get(3)
            .and_then(|m| m.as_str().parse::<i64>().ok())
            .unwrap_or(0);
        return (
            if base.is_empty() {
                "animation".to_string()
            } else {
                base
            },
            frame,
        );
    }

    if let Some(found) = any_digits_re().find(name) {
        let mut base = trim_one_sep(&name[..found.start()]);
        if base.is_empty() {
            base = name.to_string();
        }
        let frame = found.as_str().parse::<i64>().unwrap_or(0);
        return (base, frame);
    }

    let base = name.trim().to_string();
    (
        if base.is_empty() {
            "animation".to_string()
        } else {
            base
        },
        0,
    )
}

fn safe_entry_name(name: &str) -> String {
    let mut out = name
        .replace(['/', '\\'], "_")
        .replace(['\0', '\r', '\n'], "");
    out = out.trim().trim_matches('.').to_string();
    if out.is_empty() {
        "animation".to_string()
    } else {
        out
    }
}

fn unique_entry_name(name: &str, used: &mut HashSet<String>) -> String {
    let base = safe_entry_name(name);
    if used.insert(base.clone()) {
        return base;
    }
    let mut index = 2;
    loop {
        let candidate = format!("{base}_{index}");
        if used.insert(candidate.clone()) {
            return candidate;
        }
        index += 1;
    }
}

pub(crate) fn pack_groups(
    groups: Vec<(String, Vec<image::RgbaImage>)>,
    options: &PackOptions,
    filename: String,
    progress: &mut dyn FnMut(u8, &str),
) -> Result<PackResult> {
    let mut entries = Vec::new();
    let mut previews = Vec::new();
    let mut used_names = HashSet::new();
    let total = groups.len().max(1);

    for (index, (name, mut frames)) in groups.into_iter().enumerate() {
        let percent = 25 + ((index as u32 * 65) / total as u32) as u8;
        if frames.is_empty() {
            continue;
        }
        if options.remove_duplicates {
            frames = remove_consecutive_duplicates(frames);
        }
        if frames.is_empty() {
            continue;
        }

        progress(percent, &format!("Empaquetando {name}"));
        let name = unique_entry_name(&name, &mut used_names);
        let (strip, _) = build_strip(&frames, options.scale, true)
            .with_context(|| format!("No se pudo generar la cinta {name}"))?;
        add_image_entries(&mut entries, &name, &strip)?;
        previews.push(Preview {
            name,
            frames: frames.len(),
            width: strip.width(),
            height: strip.height(),
        });
    }

    if entries.is_empty() {
        bail!("No se pudo generar ninguna animación a partir de los archivos dados");
    }

    progress(92, "Creando el ZIP");
    let zip = build_zip(&entries)?;
    Ok(PackResult {
        zip,
        filename,
        previews,
    })
}

struct ZipFrame {
    name: String,
    frame: i64,
    image: image::RgbaImage,
}

pub fn pack_zip_archive(
    zip_bytes: &[u8],
    zip_filename: &str,
    options: &PackOptions,
    progress: &mut dyn FnMut(u8, &str),
) -> Result<PackResult> {
    let mut archive = ZipArchive::new(Cursor::new(zip_bytes))
        .context("El archivo subido no es un ZIP válido")?;
    let mut groups: Vec<(String, Vec<ZipFrame>)> = Vec::new();
    let total = archive.len().max(1);

    for index in 0..archive.len() {
        progress(
            6 + ((index as u32 * 14) / total as u32) as u8,
            "Leyendo los frames del ZIP",
        );
        let mut entry = archive.by_index(index)?;
        if entry.is_dir() {
            continue;
        }
        let entry_name = entry.name().to_string();
        if !entry_name.to_ascii_lowercase().ends_with(".png") {
            continue;
        }
        let mut bytes = Vec::new();
        entry
            .read_to_end(&mut bytes)
            .with_context(|| format!("No se pudo leer {entry_name} del ZIP"))?;
        let image = load_rgba(&bytes).with_context(|| format!("Imagen inválida en {entry_name}"))?;
        let base = entry_name[..entry_name.len() - 4].to_string();
        let (group_name, frame) = split_zip_frame_name(&base);

        if let Some((_, list)) = groups.iter_mut().find(|(name, _)| *name == group_name) {
            list.push(ZipFrame {
                name: entry_name,
                frame,
                image,
            });
        } else {
            groups.push((
                group_name,
                vec![ZipFrame {
                    name: entry_name,
                    frame,
                    image,
                }],
            ));
        }
    }

    if groups.is_empty() {
        bail!("El ZIP no contiene imágenes .png");
    }

    groups.sort_by(|a, b| a.0.cmp(&b.0));
    let groups = groups
        .into_iter()
        .map(|(name, mut frames)| {
            frames.sort_by_key(|frame| frame.frame);
            let _ = frames.iter().map(|frame| &frame.name).count();
            (name, frames.into_iter().map(|frame| frame.image).collect())
        })
        .collect::<Vec<_>>();

    let base = strip_ext(zip_filename);
    pack_groups(groups, options, format!("TJ-{base}.zip"), progress)
}

pub fn pack_atlas_files(
    image_bytes: &[u8],
    image_filename: &str,
    data: &[u8],
    data_filename: &str,
    options: &PackOptions,
    progress: &mut dyn FnMut(u8, &str),
) -> Result<PackResult> {
    progress(6, "Leyendo la imagen del spritesheet");
    let source = load_rgba(image_bytes).context("No se pudo leer la imagen del spritesheet")?;
    progress(12, "Leyendo los datos del atlas");
    let atlas = parse_atlas(data, data_filename)?;
    if atlas.frames.is_empty() {
        bail!("El archivo de datos no contiene frames utilizables");
    }

    let mut groups: Vec<(String, Vec<(i64, image::RgbaImage)>)> = Vec::new();
    let total = atlas.frames.len().max(1);
    for (index, frame) in atlas.frames.into_iter().enumerate() {
        progress(
            16 + ((index as u32 * 8) / total as u32) as u8,
            "Recortando los frames del atlas",
        );
        let image = cut_atlas_frame(&source, &frame);
        let (group_name, frame_number) = split_atlas_frame_name(&frame.name);
        if let Some((_, list)) = groups.iter_mut().find(|(name, _)| *name == group_name) {
            list.push((frame_number, image));
        } else {
            groups.push((group_name, vec![(frame_number, image)]));
        }
    }

    let groups = groups
        .into_iter()
        .map(|(name, mut frames)| {
            frames.sort_by_key(|(frame, _)| *frame);
            (name, frames.into_iter().map(|(_, image)| image).collect())
        })
        .collect::<Vec<_>>();

    let base = strip_ext(image_filename);
    pack_groups(groups, options, format!("TJ_{base}.zip"), progress)
}

/// Utilidad pública para tests/CLI: nombre de salida sin rutas.
pub fn output_basename(path: &str) -> String {
    basename(path)
}

/// Error helper para que el llamador no dependa de `anyhow!` directamente.
pub fn invalid_data(message: &str) -> anyhow::Error {
    anyhow!(message.to_string())
}
