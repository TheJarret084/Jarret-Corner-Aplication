# Jarret_Corner2 (Rust)

Reescritura base de **Jarret Corner** en Rust, con un solo código para:

- **Main** (portada)
- **FNMM-Descompacter** (extraer/reconstruir `.FNMM`)

## Estructura

```text
Jarret_Corner2/
├── Cargo.toml          # workspace
├── core/               # librería Rust (lógica compartida, sin UI)
│   └── src/lib.rs      # extract/rebuild FNMM + modelos de la app
└── app/                # binario Rust (servidor + UI embebida)
    ├── src/main.rs     # HTTP server + API
    └── static/         # UI (HTML/CSS/JS) embebida en el binario
```

## Por qué así

- La **lógica** vive en `core/` (Rust puro). No depende de navegador ni de sistema de archivos.
- La **UI** es web (HTML/CSS/JS) y la sirve el binario Rust. Así todo compila como un solo proyecto.
- El mismo `core/` se puede reutilizar para:
  - **Desktop/Mobile**: envolviendo esta UI + core con **Tauri v2** (un solo codebase para escritorio y Android/iOS).
  - **Web/WASM**: compilando `core/` a `wasm-bindgen` (para GitHub Pages).

> Nota sobre la UI: se usó UI web servida por Rust (en vez de Python) para que el núcleo y la app queden en un mismo codebase Rust y sea directo llevarlo a Tauri/escritorio/móvil.

## Ejecutar

```bash
cargo run -p corner_app
```

Abre:

- `http://127.0.0.1:8000/` (Main)
- `http://127.0.0.1:8000/fnmm` (FNMM-Descompacter)

Puerto opcional:

```bash
PORT=3000 cargo run -p corner_app
```

## Nota (Termux / almacenamiento externo)

Si el proyecto está en `/storage/...` (SD/almacenamiento compartido), los scripts de build pueden fallar con `Permission denied`. En ese caso compila con un target dir en almacenamiento interno:

```bash
CARGO_TARGET_DIR=/data/data/com.termux/files/usr/tmp/opencode/corner2-target cargo run -p corner_app
```

## API (core expuesto)

- `GET /api/info` — info de la app y proyectos
- `POST /api/fnmm/extract` — body: bytes del `.FNMM` → JSON con ZIP (base64) + `mapping.json`
- `POST /api/fnmm/rebuild` — JSON `{ original_fnmm_base64, optimized_zip_base64 }` → FNMM reconstruido (base64)
- `POST /api/fml/inspect?name=...` — body: bytes `.FML`/`.FMP` → info (tipo, sprites, PNGs)
- `POST /api/fml/optimize?name=...` — body: bytes `.FML`/`.FMP` → archivo optimizado (PNGs recomprimidos)
- `POST /api/fml/convert?name=...&to=fmp|fml` — body: bytes del archivo → convertido a formato inverso

## APK (GitHub Actions)

El repo incluye un proyecto **Tauri v2** (`src-tauri/`) y un workflow:

- `.github/workflows/build-android.yml`

Al hacer push a `main`/`master` (o ejecutarlo manualmente en Actions), compila el APK y lo sube como artifact:

- **Jarret-Corner-Tools-APK** (nombre de app: **Jarret Corner Tools**)

El APK empaqueta el mismo core Rust + la UI web (mismo código).
