//! Núcleo Rust de Funkier-Pacher!.
//!
//! Reúne las dos herramientas del proyecto original:
//!
//! - **Spritesheet**: convierte un ZIP de frames o una imagen + datos de atlas
//!   (XML/JSON/PLIST/ATLAS/FNT) en cintas horizontales PNG + WebP, que es el
//!   formato que usa Funky para las animaciones.
//! - **Godot Descompacter**: lee un `SpriteFrames` de Godot 4 (`.tres` de texto
//!   o `.res` binario) y recorta cada frame desde su atlas para volver a
//!   empaquetarlo como cintas.

pub mod godot;
pub mod image_util;
pub mod models;
pub mod service;
pub mod spritesheet;
pub mod util;
