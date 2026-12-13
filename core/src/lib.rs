use serde::{Deserialize, Serialize};

pub mod fml;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppInfo {
    pub name: String,
    pub description: String,
    pub version: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectInfo {
    pub id: String,
    pub title: String,
    pub description: String,
    pub route: String,
}

pub fn app_info() -> AppInfo {
    AppInfo {
        name: "Jarret Corner Tools".to_string(),
        description: "Herramientas de Jarret Corner, todo en Rust.".to_string(),
        version: env!("CARGO_PKG_VERSION").to_string(),
    }
}

pub fn projects() -> Vec<ProjectInfo> {
    vec![
        ProjectInfo {
            id: "main".to_string(),
            title: "Main".to_string(),
            description: "Portada principal de Jarret Corner Tools.".to_string(),
            route: "/".to_string(),
        },
        ProjectInfo {
            id: "fml".to_string(),
            title: "FMLDescompacter".to_string(),
            description: "Abre .FML/.FMP, inspecciona, optimiza PNGs y convierte entre ambos formatos.".to_string(),
            route: "/fml".to_string(),
        },
        ProjectInfo {
            id: "spritemap".to_string(),
            title: "Spritemap to Funky".to_string(),
            description: "Convierte spritemaps (Animation.json + spritemap1) en frames PNG por animación, listo para Funky.".to_string(),
            route: "/spritemap".to_string(),
        },
        ProjectInfo {
            id: "packer".to_string(),
            title: "Funkier Pacher".to_string(),
            description: "Empaqueta ZIP de frames o PNG + atlas en cintas PNG/WebP para Funky, y descompone SpriteFrames de Godot (.tres/.res).".to_string(),
            route: "/packer".to_string(),
        },
    ]
}
