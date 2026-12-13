use std::collections::HashMap;

use anyhow::{anyhow, Result};
use regex::Regex;

use crate::models::{GodotAnimation, GodotFrame, GodotResource, RectI};
use crate::util::basename;

fn parse_attrs(input: &str) -> HashMap<String, String> {
    let re = Regex::new(r#"([A-Za-z_][A-Za-z0-9_]*)\s*=\s*"([^"]*)""#).unwrap();
    let mut out = HashMap::new();
    for caps in re.captures_iter(input) {
        let key = caps.get(1).unwrap().as_str().to_ascii_lowercase();
        let value = caps.get(2).unwrap().as_str().to_string();
        out.insert(key, value);
    }
    out
}

fn parse_number(input: &str) -> f32 {
    input.trim().parse::<f32>().unwrap_or(0.0)
}

fn parse_named_rect(input: &str, name: &str) -> Option<RectI> {
    let pattern = format!(
        r"{name}\s*=\s*Rect2\(\s*([\d.+\-eE]+)\s*,\s*([\d.+\-eE]+)\s*,\s*([\d.+\-eE]+)\s*,\s*([\d.+\-eE]+)\s*\)"
    );
    let re = Regex::new(&pattern).ok()?;
    let caps = re.captures(input)?;
    Some(RectI::new(
        parse_number(caps.get(1)?.as_str()).round() as i32,
        parse_number(caps.get(2)?.as_str()).round() as i32,
        parse_number(caps.get(3)?.as_str()).round() as i32,
        parse_number(caps.get(4)?.as_str()).round() as i32,
    ))
}

fn parse_ext_resources(text: &str) -> HashMap<String, String> {
    let re = Regex::new(r"\[ext_resource\b([^\]]*)\]").unwrap();
    let mut out = HashMap::new();
    for caps in re.captures_iter(text) {
        let attrs = parse_attrs(caps.get(1).map(|m| m.as_str()).unwrap_or(""));
        let type_name = attrs.get("type").cloned().unwrap_or_default();
        if !type_name.to_ascii_lowercase().contains("texture") {
            continue;
        }
        let (Some(id), Some(path)) = (attrs.get("id"), attrs.get("path")) else {
            continue;
        };
        out.insert(id.clone(), basename(path));
    }
    out
}

fn block_body_end(text: &str, body_start: usize) -> usize {
    let bytes = text.as_bytes();
    let mut i = body_start;
    while i + 1 < bytes.len() {
        if bytes[i] == b'\n' && bytes[i + 1] == b'[' {
            return i;
        }
        i += 1;
    }
    text.len()
}

fn parse_atlas_map(
    text: &str,
    ext_resources: &HashMap<String, String>,
) -> HashMap<String, GodotFrame> {
    let header_re = Regex::new(r"\[sub_resource\b([^\]]*)\]").unwrap();
    let atlas_re = Regex::new(r#"atlas\s*=\s*ExtResource\(\s*"?([^")]+)"?\s*\)"#).unwrap();
    let default_atlas_id = if ext_resources.len() == 1 {
        ext_resources.keys().next().cloned().unwrap_or_else(|| "1".into())
    } else {
        "1".to_string()
    };

    let mut out = HashMap::new();
    for caps in header_re.captures_iter(text) {
        let attrs = parse_attrs(caps.get(1).map(|m| m.as_str()).unwrap_or(""));
        if attrs
            .get("type")
            .map(|value| value != "AtlasTexture")
            .unwrap_or(true)
        {
            continue;
        }
        let Some(id) = attrs.get("id").cloned() else {
            continue;
        };
        let header_end = caps.get(0).unwrap().end();
        let body_end = block_body_end(text, header_end);
        let block = &text[header_end..body_end];
        let Some(region) = parse_named_rect(block, "region") else {
            continue;
        };
        let margin = parse_named_rect(block, "margin").unwrap_or_default();
        let atlas_id = atlas_re
            .captures(block)
            .and_then(|c| c.get(1))
            .map(|m| m.as_str().trim().to_string())
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| default_atlas_id.clone());
        out.insert(id, GodotFrame::new(region, margin, atlas_id));
    }
    out
}

/// Extrae el contenido entre corchetes balanceados, ignorando corchetes que
/// estén dentro de cadenas.
fn extract_balanced_brackets(text: &str, open_index: usize) -> Option<&str> {
    let bytes = text.as_bytes();
    if bytes.get(open_index) != Some(&b'[') {
        return None;
    }
    let mut depth = 0i32;
    let mut in_string = false;
    let mut escaped = false;
    for i in open_index..bytes.len() {
        let byte = bytes[i];
        if in_string {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                in_string = false;
            }
            continue;
        }
        match byte {
            b'"' => in_string = true,
            b'[' => depth += 1,
            b']' => {
                depth -= 1;
                if depth == 0 {
                    return Some(&text[open_index + 1..i]);
                }
            }
            _ => {}
        }
    }
    None
}

/// Separa objetos `{ ... }` de primer nivel dentro de un array, ignorando
/// llaves dentro de cadenas.
fn split_top_level_brace_objects(text: &str) -> Vec<&str> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut start = None;
    let mut in_string = false;
    let mut escaped = false;
    for i in 0..bytes.len() {
        let byte = bytes[i];
        if in_string {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                in_string = false;
            }
            continue;
        }
        match byte {
            b'"' => in_string = true,
            b'{' => {
                if depth == 0 {
                    start = Some(i);
                }
                depth += 1;
            }
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    if let Some(start) = start.take() {
                        out.push(&text[start + 1..i]);
                    }
                }
            }
            _ => {}
        }
    }
    out
}

fn unique_push(list: &mut Vec<String>, value: &str) {
    if !list.iter().any(|item| item == value) {
        list.push(value.to_string());
    }
}

pub fn parse(text: &str) -> Result<GodotResource> {
    let ext_resources = parse_ext_resources(text);
    let atlas_map = parse_atlas_map(text, &ext_resources);
    if atlas_map.is_empty() {
        return Err(anyhow!(
            "No se encontraron AtlasTexture en el .tres (¿es un SpriteFrames válido?)"
        ));
    }

    let animations_header = Regex::new(r#"animations\s*=\s*\["#).unwrap();
    let name_re = Regex::new(r#""?name"?\s*:\s*&?"([^"]+)""#).unwrap();
    let frames_key_re = Regex::new(r#""?frames"?\s*:\s*\["#).unwrap();
    let sub_resource_re = Regex::new(r#"SubResource\(\s*"([^"]+)"\s*\)"#).unwrap();

    let mut animations = Vec::new();
    if let Some(header) = animations_header.find(text) {
        let open_index = header.end() - 1;
        if let Some(body) = extract_balanced_brackets(text, open_index) {
            for object in split_top_level_brace_objects(body) {
                let Some(frames_match) = frames_key_re.find(object) else {
                    continue;
                };
                let frames_open = frames_match.end() - 1;
                let Some(frames_body) = extract_balanced_brackets(object, frames_open) else {
                    continue;
                };
                let ids = sub_resource_re
                    .captures_iter(frames_body)
                    .filter_map(|caps| caps.get(1).map(|m| m.as_str().to_string()))
                    .collect::<Vec<_>>();
                let frames = ids
                    .iter()
                    .filter_map(|id| atlas_map.get(id).cloned())
                    .collect::<Vec<_>>();
                if frames.is_empty() {
                    continue;
                }
                let name = name_re
                    .captures(object)
                    .and_then(|caps| caps.get(1))
                    .map(|m| m.as_str().trim().to_string())
                    .filter(|value| !value.is_empty())
                    .unwrap_or_else(|| "animation".to_string());
                animations.push(GodotAnimation {
                    name,
                    frames,
                    merged_from: None,
                });
            }
        }
    }

    if animations.is_empty() {
        return Err(anyhow!(
            "No se encontraron animaciones en el .tres (¿es un SpriteFrames válido?)"
        ));
    }

    let mut used_atlas_ids = Vec::new();
    for animation in &animations {
        for frame in &animation.frames {
            unique_push(&mut used_atlas_ids, &frame.atlas_id);
        }
    }

    Ok(GodotResource {
        animations,
        ext_resources,
        used_atlas_ids,
    })
}
