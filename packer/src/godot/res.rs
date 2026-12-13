use std::collections::HashMap;
use std::io::Read;

use anyhow::{anyhow, bail, Context, Result};

use crate::models::{GodotAnimation, GodotFrame, GodotResource, RectI};
use crate::util::basename;

const FORMAT_VERSION_NO_NODEPATH_PROPERTY: u32 = 3;

#[derive(Debug, Clone)]
struct ExtResource {
    path: String,
}

#[derive(Debug, Clone)]
struct IntResource {
    offset: u64,
}

#[derive(Debug, Clone)]
struct ResourceData {
    type_name: String,
    props: Vec<(String, Variant)>,
}

#[derive(Debug, Clone)]
enum ObjectRef {
    Empty,
    Internal(u32),
    External(u32),
    ExternalPath(String),
}

#[derive(Debug, Clone)]
enum Variant {
    Nil,
    Bool(bool),
    Int(i32),
    Int64(i64),
    Float(f32),
    Double(f64),
    String(String),
    StringName(String),
    Vector2(f32, f32),
    Vector2i(i32, i32),
    Rect2(f32, f32, f32, f32),
    Rect2i(i32, i32, i32, i32),
    Object(ObjectRef),
    Dictionary(Vec<(Variant, Variant)>),
    Array(Vec<Variant>),
    PackedStringArray(Vec<String>),
    Other,
}

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
    big_endian: bool,
    real64: bool,
    ver_format: u32,
}

impl<'a> Reader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            pos: 0,
            big_endian: false,
            real64: false,
            ver_format: 0,
        }
    }

    fn remaining(&self) -> usize {
        self.data.len().saturating_sub(self.pos)
    }

    fn ensure(&self, len: usize) -> Result<()> {
        if self.pos.saturating_add(len) > self.data.len() {
            bail!("Archivo .res truncado o corrupto");
        }
        Ok(())
    }

    fn seek(&mut self, pos: usize) -> Result<()> {
        if pos > self.data.len() {
            bail!("Offset fuera del archivo .res: {pos}");
        }
        self.pos = pos;
        Ok(())
    }

    fn skip(&mut self, len: usize) -> Result<()> {
        self.ensure(len)?;
        self.pos += len;
        Ok(())
    }

    fn align4(&mut self) -> Result<()> {
        let aligned = (self.pos + 3) & !3;
        self.seek(aligned)
    }

    fn read_bytes(&mut self, len: usize) -> Result<&'a [u8]> {
        self.ensure(len)?;
        let out = &self.data[self.pos..self.pos + len];
        self.pos += len;
        Ok(out)
    }

    fn read_u8(&mut self) -> Result<u8> {
        let bytes = self.read_bytes(1)?;
        Ok(bytes[0])
    }

    fn read_u16(&mut self) -> Result<u16> {
        let bytes = self.read_bytes(2)?;
        let arr = [bytes[0], bytes[1]];
        Ok(if self.big_endian {
            u16::from_be_bytes(arr)
        } else {
            u16::from_le_bytes(arr)
        })
    }

    fn read_u32(&mut self) -> Result<u32> {
        let bytes = self.read_bytes(4)?;
        let arr = [bytes[0], bytes[1], bytes[2], bytes[3]];
        Ok(if self.big_endian {
            u32::from_be_bytes(arr)
        } else {
            u32::from_le_bytes(arr)
        })
    }

    fn read_i32(&mut self) -> Result<i32> {
        Ok(self.read_u32()? as i32)
    }

    fn read_u64(&mut self) -> Result<u64> {
        let bytes = self.read_bytes(8)?;
        let arr = [
            bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
        ];
        Ok(if self.big_endian {
            u64::from_be_bytes(arr)
        } else {
            u64::from_le_bytes(arr)
        })
    }

    fn read_i64(&mut self) -> Result<i64> {
        Ok(self.read_u64()? as i64)
    }

    fn read_f32(&mut self) -> Result<f32> {
        Ok(f32::from_bits(self.read_u32()?))
    }

    fn read_f64(&mut self) -> Result<f64> {
        Ok(f64::from_bits(self.read_u64()?))
    }

    fn read_real(&mut self) -> Result<f64> {
        if self.real64 {
            self.read_f64()
        } else {
            Ok(self.read_f32()? as f64)
        }
    }

    fn read_unicode_string(&mut self) -> Result<String> {
        let len = self.read_u32()? as usize;
        if len == 0 {
            return Ok(String::new());
        }
        let bytes = self.read_bytes(len)?;
        let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
        Ok(String::from_utf8_lossy(&bytes[..end]).to_string())
    }

    fn read_string_index(&mut self, string_table: &[String]) -> Result<String> {
        let id = self.read_u32()?;
        if id & 0x8000_0000 != 0 {
            let len = (id & 0x7FFF_FFFF) as usize;
            if len == 0 {
                return Ok(String::new());
            }
            let bytes = self.read_bytes(len)?;
            let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
            Ok(String::from_utf8_lossy(&bytes[..end]).to_string())
        } else {
            string_table
                .get(id as usize)
                .cloned()
                .ok_or_else(|| anyhow!("Índice de string inválido en .res: {id}"))
        }
    }

    fn read_variant(&mut self, string_table: &[String]) -> Result<Variant> {
        let kind = self.read_u32()?;
        let variant = match kind {
            1 => Variant::Nil,
            2 => Variant::Bool(self.read_u32()? != 0),
            3 => Variant::Int(self.read_i32()?),
            4 => Variant::Float(self.read_real()? as f32),
            5 => Variant::String(self.read_unicode_string()?),
            10 => {
                let x = self.read_real()? as f32;
                let y = self.read_real()? as f32;
                Variant::Vector2(x, y)
            }
            11 => {
                let x = self.read_real()? as f32;
                let y = self.read_real()? as f32;
                let w = self.read_real()? as f32;
                let h = self.read_real()? as f32;
                Variant::Rect2(x, y, w, h)
            }
            12 => {
                self.skip_real(3)?;
                Variant::Other
            }
            13 => {
                self.skip_real(4)?;
                Variant::Other
            }
            14 => {
                self.skip_real(4)?;
                Variant::Other
            }
            15 => {
                self.skip_real(6)?;
                Variant::Other
            }
            16 => {
                self.skip_real(9)?;
                Variant::Other
            }
            17 => {
                self.skip_real(12)?;
                Variant::Other
            }
            18 => {
                self.skip_real(6)?;
                Variant::Other
            }
            20 => {
                let _ = self.read_f32()?;
                let _ = self.read_f32()?;
                let _ = self.read_f32()?;
                let _ = self.read_f32()?;
                Variant::Other
            }
            22 => {
                let name_count = self.read_u16()? as usize;
                let mut subname_count = self.read_u16()? as usize;
                let _absolute = subname_count & 0x8000 != 0;
                subname_count &= 0x7FFF;
                if self.ver_format < FORMAT_VERSION_NO_NODEPATH_PROPERTY {
                    subname_count += 1;
                }
                for _ in 0..name_count {
                    let _ = self.read_string_index(string_table)?;
                }
                for _ in 0..subname_count {
                    let _ = self.read_string_index(string_table)?;
                }
                Variant::Other
            }
            23 => {
                let _ = self.read_u32()?;
                Variant::Other
            }
            24 => {
                let objtype = self.read_u32()?;
                let object = match objtype {
                    0 => ObjectRef::Empty,
                    1 => {
                        let _type_name = self.read_unicode_string()?;
                        let path = self.read_unicode_string()?;
                        ObjectRef::ExternalPath(path)
                    }
                    2 => ObjectRef::Internal(self.read_u32()?),
                    3 => ObjectRef::External(self.read_u32()?),
                    _ => bail!("Tipo de objeto desconocido en .res: {objtype}"),
                };
                Variant::Object(object)
            }
            26 => {
                let len = (self.read_u32()? & 0x7FFF_FFFF) as usize;
                let mut pairs = Vec::with_capacity(len.min(1_000_000));
                for _ in 0..len {
                    let key = self.read_variant(string_table)?;
                    let value = self.read_variant(string_table)?;
                    pairs.push((key, value));
                }
                Variant::Dictionary(pairs)
            }
            30 => {
                let len = (self.read_u32()? & 0x7FFF_FFFF) as usize;
                let mut values = Vec::with_capacity(len.min(1_000_000));
                for _ in 0..len {
                    values.push(self.read_variant(string_table)?);
                }
                Variant::Array(values)
            }
            31 => {
                let len = self.read_u32()? as usize;
                self.skip(len)?;
                self.align4()?;
                Variant::Other
            }
            32 => {
                let len = self.read_u32()? as usize;
                self.skip(len.saturating_mul(4))?;
                Variant::Other
            }
            33 => {
                let len = self.read_u32()? as usize;
                self.skip(len.saturating_mul(4))?;
                Variant::Other
            }
            34 => {
                let len = self.read_u32()? as usize;
                let mut values = Vec::with_capacity(len.min(1_000_000));
                for _ in 0..len {
                    values.push(self.read_unicode_string()?);
                }
                Variant::PackedStringArray(values)
            }
            35 => {
                let len = self.read_u32()? as usize;
                self.skip_real(len.saturating_mul(3))?;
                Variant::Other
            }
            36 => {
                let len = self.read_u32()? as usize;
                self.skip(len.saturating_mul(16))?;
                Variant::Other
            }
            37 => {
                let len = self.read_u32()? as usize;
                self.skip_real(len.saturating_mul(2))?;
                Variant::Other
            }
            40 => Variant::Int64(self.read_i64()?),
            41 => Variant::Double(self.read_f64()?),
            42 | 43 => Variant::Other,
            44 => Variant::StringName(self.read_unicode_string()?),
            45 => {
                let x = self.read_i32()?;
                let y = self.read_i32()?;
                Variant::Vector2i(x, y)
            }
            46 => {
                let x = self.read_i32()?;
                let y = self.read_i32()?;
                let w = self.read_i32()?;
                let h = self.read_i32()?;
                Variant::Rect2i(x, y, w, h)
            }
            47 => {
                self.skip(12)?;
                Variant::Other
            }
            48 => {
                let len = self.read_u32()? as usize;
                self.skip(len.saturating_mul(8))?;
                Variant::Other
            }
            49 => {
                let len = self.read_u32()? as usize;
                self.skip(len.saturating_mul(8))?;
                Variant::Other
            }
            50 => {
                self.skip_real(4)?;
                Variant::Other
            }
            51 => {
                self.skip(16)?;
                Variant::Other
            }
            52 => {
                self.skip_real(16)?;
                Variant::Other
            }
            53 => {
                let len = self.read_u32()? as usize;
                self.skip_real(len.saturating_mul(4))?;
                Variant::Other
            }
            other => bail!("Variante de Godot desconocida en .res: {other}"),
        };
        Ok(variant)
    }

    fn skip_real(&mut self, count: usize) -> Result<()> {
        let size = if self.real64 { 8 } else { 4 };
        self.skip(count.saturating_mul(size))
    }
}

fn decompress_rscc(data: &[u8]) -> Result<Vec<u8>> {
    if data.len() < 20 || &data[..4] != b"RSCC" {
        bail!("Cabecera RSCC inválida");
    }

    let mut reader = Reader::new(&data[4..]);
    let cmode = reader.read_u32()?;
    let block_size = reader.read_u32()? as usize;
    let read_total = reader.read_u32()? as usize;
    if block_size == 0 {
        bail!("El .res comprimido tiene block_size 0");
    }

    let block_count = read_total / block_size + 1;
    let mut sizes = Vec::with_capacity(block_count);
    for _ in 0..block_count {
        sizes.push(reader.read_u32()? as usize);
    }

    let mut offset = reader.pos;
    let mut out = Vec::with_capacity(read_total);
    for (index, compressed_size) in sizes.iter().enumerate() {
        let end = offset
            .checked_add(*compressed_size)
            .ok_or_else(|| anyhow!("Tamaño de bloque inválido en .res"))?;
        if end > data.len() - 4 {
            bail!("Bloque comprimido fuera del archivo .res");
        }
        let block = &data[4 + offset..4 + end];
        let decompressed = match cmode {
            1 => {
                let mut decoder = flate2::read::ZlibDecoder::new(block);
                let mut buffer = Vec::new();
                decoder.read_to_end(&mut buffer)?;
                buffer
            }
            2 => {
                let mut decoder = ruzstd::decoding::StreamingDecoder::new(block)
                    .context("Cabecera zstd inválida en .res")?;
                let mut buffer = Vec::new();
                decoder
                    .read_to_end(&mut buffer)
                    .context("No se pudo descomprimir zstd del .res")?;
                buffer
            }
            3 => {
                let mut decoder = flate2::read::GzDecoder::new(block);
                let mut buffer = Vec::new();
                decoder.read_to_end(&mut buffer)?;
                buffer
            }
            other => bail!("Modo de compresión de Godot no soportado: {other}"),
        };

        let expected = if block_count == 1 {
            read_total
        } else if index == block_count - 1 {
            read_total % block_size
        } else {
            block_size
        };
        if decompressed.len() < expected {
            bail!(
                "Bloque .res descomprimido incompleto: {} < {}",
                decompressed.len(),
                expected
            );
        }
        out.extend_from_slice(&decompressed[..expected]);
        offset = end;
    }

    if out.len() != read_total {
        bail!(
            "Tamaño descomprimido incorrecto en .res: {} != {}",
            out.len(),
            read_total
        );
    }
    Ok(out)
}

fn as_str(value: &Variant) -> Option<&str> {
    match value {
        Variant::String(value) | Variant::StringName(value) => Some(value.as_str()),
        _ => None,
    }
}

fn dict_get<'a>(pairs: &'a [(Variant, Variant)], key: &str) -> Option<&'a Variant> {
    pairs
        .iter()
        .find(|(candidate, _)| as_str(candidate) == Some(key))
        .map(|(_, value)| value)
}

fn prop<'a>(resource: &'a ResourceData, name: &str) -> Option<&'a Variant> {
    resource
        .props
        .iter()
        .find(|(candidate, _)| candidate == name)
        .map(|(_, value)| value)
}

fn rect_from_variant(value: &Variant) -> Option<RectI> {
    match value {
        Variant::Rect2(x, y, w, h) => Some(RectI::new(
            x.round() as i32,
            y.round() as i32,
            w.round() as i32,
            h.round() as i32,
        )),
        Variant::Rect2i(x, y, w, h) => Some(RectI::new(*x, *y, *w, *h)),
        _ => None,
    }
}

fn unique_push(list: &mut Vec<String>, value: &str) {
    if !value.is_empty() && !list.iter().any(|item| item == value) {
        list.push(value.to_string());
    }
}

pub fn parse(data: &[u8]) -> Result<GodotResource> {
    let payload_owned = if data.starts_with(b"RSCC") {
        decompress_rscc(data)?
    } else if data.starts_with(b"RSRC") {
        data[4..].to_vec()
    } else {
        bail!("El archivo no parece ser un recurso binario de Godot (.res)");
    };
    let payload = if payload_owned.starts_with(b"RSRC") {
        &payload_owned[4..]
    } else {
        &payload_owned[..]
    };

    let mut reader = Reader::new(payload);
    let big_endian = reader.read_u32()? != 0;
    reader.big_endian = big_endian;
    let use_real64 = reader.read_u32()? != 0;
    let _ver_major = reader.read_u32()?;
    let _ver_minor = reader.read_u32()?;
    let ver_format = reader.read_u32()?;
    reader.ver_format = ver_format;

    let _type_name = reader.read_unicode_string()?;
    let _importmd_offset = reader.read_u64()?;
    let flags = reader.read_u32()?;
    let using_uids = flags & 2 != 0;
    reader.real64 = use_real64 || (flags & 4 != 0);
    let _uid = reader.read_u64()?;
    if flags & 8 != 0 {
        let _script_class = reader.read_unicode_string()?;
    }
    for _ in 0..11 {
        let _reserved = reader.read_u32()?;
    }

    let string_count = reader.read_u32()? as usize;
    let mut string_table = Vec::with_capacity(string_count.min(1_000_000));
    for _ in 0..string_count {
        string_table.push(reader.read_unicode_string()?);
    }

    let ext_count = reader.read_u32()? as usize;
    let mut external = Vec::with_capacity(ext_count.min(1_000_000));
    for _ in 0..ext_count {
        let _type_name = reader.read_unicode_string()?;
        let path = reader.read_unicode_string()?;
        if using_uids {
            let _uid = reader.read_u64()?;
        }
        external.push(ExtResource { path });
    }

    let int_count = reader.read_u32()? as usize;
    let mut internal = Vec::with_capacity(int_count.min(1_000_000));
    for _ in 0..int_count {
        let _path = reader.read_unicode_string()?;
        let offset = reader.read_u64()?;
        internal.push(IntResource { offset });
    }

    let mut resources = Vec::with_capacity(internal.len());
    for resource in &internal {
        reader.seek(resource.offset as usize)?;
        let type_name = reader.read_unicode_string()?;
        let prop_count = reader.read_u32()? as usize;
        let mut props = Vec::with_capacity(prop_count.min(1_000_000));
        for _ in 0..prop_count {
            let name = reader.read_string_index(&string_table)?;
            let value = reader.read_variant(&string_table)?;
            props.push((name, value));
        }
        resources.push(ResourceData { type_name, props });
    }

    let sprite_frames = resources
        .iter()
        .rev()
        .find(|resource| resource.type_name == "SpriteFrames")
        .ok_or_else(|| {
            anyhow!("El .res no contiene un recurso SpriteFrames (¿es el archivo correcto?)")
        })?;

    let animations_value = prop(sprite_frames, "animations")
        .ok_or_else(|| anyhow!("El SpriteFrames del .res no tiene animaciones"))?;
    let Variant::Array(animation_values) = animations_value else {
        bail!("La propiedad animations del .res no es un array");
    };

    let mut animations = Vec::new();
    for animation_value in animation_values {
        let Variant::Dictionary(animation_pairs) = animation_value else {
            continue;
        };
        let name = dict_get(animation_pairs, "name")
            .and_then(as_str)
            .unwrap_or("animation")
            .trim()
            .to_string();
        let Some(Variant::Array(frame_values)) = dict_get(animation_pairs, "frames") else {
            continue;
        };

        let mut frames = Vec::new();
        for frame_value in frame_values {
            let Variant::Dictionary(frame_pairs) = frame_value else {
                continue;
            };
            let Some(Variant::Object(ObjectRef::Internal(index))) =
                dict_get(frame_pairs, "texture")
            else {
                continue;
            };
            let Some(atlas_resource) = resources.get(*index as usize) else {
                continue;
            };
            if atlas_resource.type_name != "AtlasTexture" {
                continue;
            }
            let Some(region) = prop(atlas_resource, "region").and_then(rect_from_variant) else {
                continue;
            };
            let margin = prop(atlas_resource, "margin")
                .and_then(rect_from_variant)
                .unwrap_or_default();
            let atlas_id = match prop(atlas_resource, "atlas") {
                Some(Variant::Object(ObjectRef::External(index))) => external
                    .get(*index as usize)
                    .map(|resource| resource.path.clone())
                    .unwrap_or_default(),
                Some(Variant::Object(ObjectRef::ExternalPath(path))) => path.clone(),
                _ => {
                    if external.len() == 1 {
                        external[0].path.clone()
                    } else {
                        String::new()
                    }
                }
            };
            let atlas_id = if atlas_id.is_empty() {
                if external.len() == 1 {
                    external[0].path.clone()
                } else {
                    "1".to_string()
                }
            } else {
                atlas_id
            };
            frames.push(GodotFrame::new(region, margin, atlas_id));
        }

        if !frames.is_empty() {
            animations.push(GodotAnimation {
                name: if name.is_empty() {
                    "animation".to_string()
                } else {
                    name
                },
                frames,
                merged_from: None,
            });
        }
    }

    if animations.is_empty() {
        bail!("No se encontraron animaciones con frames resolubles en el .res");
    }

    let mut ext_resources = HashMap::new();
    for (index, resource) in external.iter().enumerate() {
        let name = basename(&resource.path);
        ext_resources.insert(resource.path.clone(), name.clone());
        ext_resources.insert(index.to_string(), name);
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
