# Jarret Corner Tools (Rust)

Herramientas de **Jarret Corner** reescritas en Rust, con un solo código para web, escritorio y Android.

## Herramientas

- **FMLDescompacter**
  - Abre `.FML` y `.FMP`
  - Inspecciona el contenido (sprites, animaciones, PNGs)
  - Optimiza/recomprime los PNG internos
  - Convierte **FML → FMP** y **FMP → FML**
- **Spritemap → Funky**
  - Sube `Animation.json`, `spritemap1.json`, `spritemap1.png` (y opcionalmente `anims.xml` / `anims.json`)
  - Detecta automáticamente las animaciones del proyecto
  - Exporta sus frames PNG por animación (estilo FNF) en un ZIP
  - Exportación opcional a `.ase` si hay Aseprite CLI
- **Funkier Pacher**
  - **ZIP de frames** → cintas horizontales `PNG` + `WebP` por animación
  - **PNG + datos de atlas** (XML/JSON/PLIST/ATLAS/FNT) → cintas
  - **Godot Descompacter**: lee `SpriteFrames` de Godot 4 (`.tres` de texto o `.res` binario), recorta sus frames y los vuelve cintas
  - Escala y eliminación de frames duplicados consecutivos

La UI se sirve desde el propio binario Rust; no hay servidor Python ni dependencias de Node.

## Estructura

```text
Jarret_Corner2/
├── Cargo.toml             # workspace
├── core/                  # lógica Rust compartida (sin UI)
│   └── src/fml.rs         # inspección, optimización y conversión FML/FMP
├── spritemap/             # port Rust de Spritemap to Funky (MIT)
│   ├── src/parser.rs      # Animation.json / spritemap1.json / anims.xml
│   ├── src/render.rs      # composición de símbolos y frames
│   ├── src/exporter.rs    # exportación de PNG / .ase
│   └── src/service.rs     # análisis de proyecto + ZIP para la UI
├── packer/                # Funkier Pacher (cintas + Godot SpriteFrames)
│   ├── src/spritesheet.rs # ZIP de frames y PNG + atlas → cintas
│   ├── src/godot/         # .tres / .res de Godot 4 → frames
│   └── src/service.rs     # fachada con progreso para la app
├── app/                   # binario Rust (servidor HTTP + UI embebida)
│   ├── src/lib.rs         # rutas, jobs en segundo plano, sesiones
│   └── static/            # UI (HTML/CSS/JS) embebida en el binario
└── src-tauri/             # Tauri v2 para escritorio y Android
```

## Ejecutar

```bash
cargo run -p corner_app
```

Rutas:

- `http://127.0.0.1:8000/` — Main
- `http://127.0.0.1:8000/fml` — FMLDescompacter
- `http://127.0.0.1:8000/spritemap` — Spritemap → Funky
- `http://127.0.0.1:8000/packer` — Funkier Pacher

Puerto opcional:

```bash
PORT=3000 cargo run -p corner_app
```

## Nota (Termux / almacenamiento externo)

Si el proyecto está en `/storage/...` los scripts de build pueden fallar con `Permission denied`. Compila con un target dir en almacenamiento interno:

```bash
CARGO_TARGET_DIR=/data/data/com.termux/files/usr/tmp/opencode/corner2-target cargo run -p corner_app
```

> Los perfiles `dev` están optimizados (`opt-level = 2`) para que la conversión de archivos grandes sea usable también en el APK de debug. En Android las sesiones del exportador usan la caché de la app (`JARRET_WORK_DIR`).

## API

Todas las operaciones pesadas corren en un hilo aparte y exponen progreso.

- `GET /api/info` — info de la app y herramientas
- `POST /api/fml/inspect?name=...` — body: bytes `.FML`/`.FMP` → info (tipo, sprites, PNGs)
- `POST /api/fml/optimize?name=...` — body: bytes → `{ "id": "job..." }`
- `POST /api/fml/convert?name=...&to=fmp|fml` — body: bytes → `{ "id": "job..." }`
- `GET /api/job/status?id=...` — `{ done, percent, stage, error, out_name }`
- `GET /api/job/download?id=...` — descarga el resultado (binario)

### Spritemap (sesiones en disco)

- `POST /api/spritemap/new` → `{ id, files }`
- `POST /api/spritemap/add?id=...&name=...` — body: archivo o ZIP → lista actualizada
- `GET /api/spritemap/list?id=...`
- `POST /api/spritemap/remove?id=...&name=...`
- `POST /api/spritemap/clear?id=...`
- `GET /api/spritemap/scan?id=...` — archivos detectados + lista de animaciones
- `GET /api/spritemap/atlas?id=...` — PNG del atlas (vista previa)
- `POST /api/spritemap/export?id=...` — `{ anims, export_frames, export_ase, aseprite_path, name }` → `{ id: "job..." }`

### Funkier Pacher (sesiones en disco)

- `POST /api/packer/new` → `{ id, files }`
- `POST /api/packer/add?id=...&name=...` — body: archivo (ZIP, PNG, datos, `.tres`/`.res`)
- `GET /api/packer/list?id=...`
- `POST /api/packer/remove?id=...&name=...`
- `POST /api/packer/clear?id=...`
- `POST /api/packer/export?id=...` — `{ mode, zip, image, data, sprite_frames, scale, remove_duplicates, name }` → `{ id: "job..." }`
  - `mode`: `zip` (ZIP de frames), `atlas` (PNG + datos) o `godot` (ZIP completo o `.tres/.res` + imagen)

## APK (GitHub Actions)

Workflow: `.github/workflows/build-android.yml`

Al hacer push a `main`/`master` (o ejecutarlo manualmente) compila el APK con Tauri v2 y lo sube como artifact:

- **Jarret-Corner-Tools-APK** → `Jarret-Corner-Tools.apk`
- Nombre de app / package: **Jarret Corner Tools** (`com.jarretlabs.tools`)

El workflow habilita tráfico HTTP local (`usesCleartextTraffic`) para que el WebView de Android pueda hablar con el servidor Rust en `127.0.0.1:8765`.

En Android la app carga la UI embebida y usa el servidor local solo para la API. Los selectores de archivo están pensados para el WebView (input oculto + toque explícito, sin filtros MIME que oculten `.fml`/`.tres`). Las descargas se abren en el navegador del sistema, porque Android WebView no puede guardar URLs `blob:`.

## Créditos

- **Spritemap to Funky** — port Rust original de [TheJarret084/Spritemap-to-Funky](https://github.com/TheJarret084/Spritemap-to-Funky) (MIT). Este workspace reutiliza su núcleo de parseo/render/exportación bajo licencia MIT.
- **Funkier Pacher** — lógica de empaquetado y Godot portada del backend Rust original de Jarret Corner (`projects/Funkier-Pacher!--Rework/backend`).
