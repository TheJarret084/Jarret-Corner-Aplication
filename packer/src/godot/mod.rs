pub mod pack;
pub mod res;
pub mod tres;

use anyhow::{bail, Result};

use crate::models::GodotResource;
use crate::util::strip_ext;

/// Parsea un `.tres` (texto) o `.res` (binario Godot 4) de tipo SpriteFrames.
/// La detección se hace por contenido: `RSCC`/`RSRC` es binario; el resto se
/// trata como texto aunque el nombre no tenga la extensión esperada.
pub fn parse(data: &[u8], filename: &str) -> Result<GodotResource> {
    if data.starts_with(b"RSCC") || data.starts_with(b"RSRC") {
        return res::parse(data);
    }

    let text = std::str::from_utf8(data).map_err(|_| {
        anyhow::anyhow!(
            "El archivo {} no es texto UTF-8 ni un .res binario de Godot",
            strip_ext(filename)
        )
    })?;
    if !text.contains("SpriteFrames") {
        bail!(
            "El archivo {} no parece ser un SpriteFrames de Godot",
            strip_ext(filename)
        );
    }
    tres::parse(text)
}
