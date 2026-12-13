//! Núcleo de Spritemap to Funky (port Rust, MIT).
//!
//! Basado en https://github.com/TheJarret084/Spritemap-to-Funky (carpeta `app/`).
//! Aquí solo se expone la lógica de parseo/render/exportación; la UI vive en
//! `corner_app`.

pub mod animlist;
pub mod exporter;
pub mod exporter_ase;
pub mod i18n;
pub mod math;
pub mod parser;
pub mod render;
pub mod service;
pub mod types;
pub mod utils;

pub use animlist::{AnimItem, ProjectPaths};
pub use exporter::{run_export, ExportRequest};
