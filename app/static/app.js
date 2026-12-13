/* Jarret Corner Tools - frontend controller (Rust backend) */
(function () {
  'use strict';

  // Si la página la sirve el backend local (127.0.0.1:PUERTO), usa rutas
  // relativas. Si Tauri carga los assets embebidos, apunta al servidor Rust.
  const isLocalBackend = (location.hostname === '127.0.0.1' || location.hostname === 'localhost') && location.port !== '';
  const API_BASE = isLocalBackend ? '' : 'http://127.0.0.1:8765';
  const TAURI = window.__TAURI__;
  const inTauri = !!(TAURI && TAURI.core && typeof TAURI.core.invoke === 'function');
  const $ = (id) => document.getElementById(id);

  /* ------------------------------------------------------------------ */
  /* Router                                                              */
  /* ------------------------------------------------------------------ */
  const VIEWS = { '/': 'view-main', '/fml': 'view-fml', '/spritemap': 'view-spritemap', '/packer': 'view-packer' };

  function showRoute(path) {
    if (!VIEWS[path]) path = '/';
    document.querySelectorAll('.view').forEach((v) => v.classList.add('hidden'));
    const view = $(VIEWS[path]);
    if (view) view.classList.remove('hidden');
    document.querySelectorAll('.nav-pill').forEach((b) => {
      b.classList.toggle('active', b.dataset.route === path);
    });
    window.scrollTo(0, 0);
  }

  function navigate(path) {
    if (location.pathname !== path) history.pushState({}, '', path);
    showRoute(path);
  }

  document.addEventListener('click', (e) => {
    const el = e.target.closest('[data-route]');
    if (el) {
      e.preventDefault();
      navigate(el.dataset.route);
    }
  });
  window.addEventListener('popstate', () => showRoute(location.pathname));
  showRoute(location.pathname);

  /* ------------------------------------------------------------------ */
  /* Helpers                                                             */
  /* ------------------------------------------------------------------ */
  function readFile(file) {
    return new Promise((resolve, reject) => {
      const fr = new FileReader();
      fr.onload = () => resolve(new Uint8Array(fr.result));
      fr.onerror = () => reject(new Error('No se pudo leer el archivo'));
      fr.readAsArrayBuffer(file);
    });
  }

  function formatBytes(n) {
    if (!n && n !== 0) return '';
    const units = ['B', 'KB', 'MB', 'GB'];
    let i = 0, v = n;
    while (v >= 1024 && i < units.length - 1) { v /= 1024; i++; }
    return `${v.toFixed(v >= 100 || i === 0 ? 0 : 1)} ${units[i]}`;
  }

  function saveBlob(blob, name) {
    const url = URL.createObjectURL(blob);
    const a = document.createElement('a');
    a.href = url;
    a.download = name || 'download';
    document.body.appendChild(a);
    a.click();
    setTimeout(() => { URL.revokeObjectURL(url); a.remove(); }, 4000);
  }

  /** Abre una URL fuera del WebView (navegador del sistema). */
  function openExternal(url) {
    if (inTauri) return TAURI.core.invoke('open_external', { url });
    window.open(url, '_blank');
    return Promise.resolve();
  }

  /** Enlace de descarga directa que funciona también en el WebView de Tauri. */
  function makeDownloadLink(url, name) {
    const link = document.createElement('a');
    link.className = 'btn ghost';
    link.textContent = 'Abrir enlace directo';
    link.href = url;
    link.download = name;
    if (inTauri) {
      link.addEventListener('click', (e) => {
        e.preventDefault();
        openExternal(url).catch((err) => alert('No se pudo abrir el navegador: ' + err.message));
      });
    }
    return link;
  }

  function downloadJob(id, name) {
    const url = API_BASE + '/api/job/download?id=' + encodeURIComponent(id);
    // En Android/WebView las descargas blob: no existen fuera del WebView.
    // Abrimos el enlace HTTP en el navegador del sistema para que lo guarde.
    if (inTauri) {
      return openExternal(url).then(() => null);
    }
    return fetch(url)
      .then((res) => {
        if (!res.ok) {
          return res.json().then((d) => { throw new Error(d.error || 'No se pudo descargar'); });
        }
        return res.blob();
      })
      .then((blob) => {
        saveBlob(blob, name);
        return blob.size;
      });
  }

  function downloadLog(name, size, log) {
    if (size === null) log(`Descarga abierta en el navegador: ${name}`);
    else log(`Descargado: ${name} (${formatBytes(size)})`);
  }

  /**
   * Selector de archivos robusto para Android WebView:
   * el input real queda oculto y el toque/teclado del recuadro lo dispara.
   * Usamos `accept="*/*"` y validamos la extensión en JS porque algunos
   * gestores de archivos de Android ocultan las extensiones desconocidas
   * (.fml, .fmp, .tres...).
   */
  function bindPicker(zoneId, inputId, onFiles, validate) {
    const zone = $(zoneId);
    const input = $(inputId);
    if (!zone || !input) return;

    const open = (e) => {
      if (e.target === input) return;
      e.preventDefault();
      input.click();
    };
    zone.addEventListener('click', open);
    zone.addEventListener('keydown', (e) => {
      if (e.key === 'Enter' || e.key === ' ') open(e);
    });

    input.addEventListener('change', () => {
      const files = Array.from(input.files || []);
      input.value = '';
      if (!files.length) return;
      if (validate) {
        const bad = files.filter((f) => !validate(f));
        if (bad.length) {
          alert('Archivo no válido: ' + bad.map((f) => f.name).join(', '));
          return;
        }
      }
      onFiles(files);
    });

    zone.addEventListener('dragover', (e) => { e.preventDefault(); zone.classList.add('over'); });
    zone.addEventListener('dragleave', () => zone.classList.remove('over'));
    zone.addEventListener('drop', (e) => {
      e.preventDefault();
      zone.classList.remove('over');
      const files = Array.from((e.dataTransfer && e.dataTransfer.files) || []);
      if (!files.length) return;
      if (validate) {
        const bad = files.filter((f) => !validate(f));
        if (bad.length) {
          alert('Archivo no válido: ' + bad.map((f) => f.name).join(', '));
          return;
        }
      }
      onFiles(files);
    });
  }

  function fileExt(name) {
    const lower = (name || '').toLowerCase();
    return lower.includes('.') ? lower.split('.').pop() : '';
  }

  /* ------------------------------------------------------------------ */
  /* Job engine with progress bar + timer                                */
  /* ------------------------------------------------------------------ */
  function makeJobUI(prefix) {
    const ui = {
      card: $(prefix + 'JobCard'),
      stage: $(prefix + 'Stage'),
      pct: $(prefix + 'Pct'),
      bar: $(prefix + 'Bar'),
      elapsed: $(prefix + 'Elapsed'),
      cancel: $(prefix + 'Cancel'),
      timer: null,
      started: 0,
      cancelled: false,
      onCancel: null,
      update(percent, stage) {
        const p = Math.max(0, Math.min(100, Math.round(percent || 0)));
        if (ui.bar) ui.bar.style.width = p + '%';
        if (ui.pct) ui.pct.textContent = p + '%';
        if (stage && ui.stage) ui.stage.textContent = stage;
      },
      start() {
        ui.cancelled = false;
        if (ui.bar) ui.bar.classList.remove('error');
        ui.started = Date.now();
        ui.update(0, 'Preparando…');
        if (ui.card) ui.card.classList.remove('hidden');
        if (ui.elapsed) ui.elapsed.textContent = '0.0 s';
        clearInterval(ui.timer);
        ui.timer = setInterval(() => {
          if (!ui.started) return;
          const s = (Date.now() - ui.started) / 1000;
          if (ui.elapsed) ui.elapsed.textContent = s.toFixed(1) + ' s';
        }, 100);
      },
      stop() {
        clearInterval(ui.timer);
        ui.timer = null;
      },
      fail(msg) {
        ui.stop();
        ui.update(100, 'Error');
        if (ui.bar) ui.bar.classList.add('error');
        if (ui.stage) ui.stage.textContent = msg || 'Error';
      },
      done(stage) {
        ui.stop();
        ui.update(100, stage || 'Completado');
        if (ui.bar) ui.bar.classList.remove('error');
      },
    };
    if (ui.cancel) {
      ui.cancel.addEventListener('click', () => {
        ui.cancelled = true;
        ui.stop();
        if (ui.stage) ui.stage.textContent = 'Cancelado en la interfaz (el servidor puede terminar el trabajo)';
        if (typeof ui.onCancel === 'function') ui.onCancel();
      });
    }
    return ui;
  }

  /** Sube un archivo con progreso y luego espera el job hasta que termine. */
  function runFileJob(opts) {
    const { url, file, ui } = opts;
    ui.start();
    ui.update(1, 'Subiendo archivo…');

    return new Promise((resolve, reject) => {
      const xhr = new XMLHttpRequest();
      xhr.open('POST', API_BASE + url);
      xhr.setRequestHeader('Content-Type', 'application/octet-stream');
      xhr.upload.onprogress = (ev) => {
        if (ev.lengthComputable) {
          const p = 2 + (ev.loaded / ev.total) * 18; // 2%..20%
          ui.update(p, `Subiendo ${formatBytes(ev.loaded)} / ${formatBytes(ev.total)}`);
        }
      };
      xhr.onerror = () => { ui.fail('Error de red al subir'); reject(new Error('Error de red')); };
      xhr.onload = () => {
        let data = {};
        try { data = JSON.parse(xhr.responseText); } catch (_) {}
        if (xhr.status < 200 || xhr.status >= 300 || !data.id) {
          const msg = data.error || ('Error HTTP ' + xhr.status);
          ui.fail(msg);
          if (opts.log) opts.log('Error: ' + msg);
          reject(new Error(msg));
          return;
        }
        ui.update(20, 'Procesando en Rust…');
        pollJob(data.id, ui, opts.onDone).then(resolve).catch(reject);
      };

      readFile(file).then((bytes) => xhr.send(bytes)).catch((err) => {
        ui.fail(err.message);
        reject(err);
      });
    }).catch((err) => { if (opts.onError) opts.onError(err); });
  }

  function pollJob(id, ui, onDone) {
    return new Promise((resolve, reject) => {
      let misses = 0;
      const tick = () => {
        if (ui.cancelled) { resolve(); return; }
        fetch(API_BASE + '/api/job/status?id=' + encodeURIComponent(id))
          .then((r) => r.json())
          .then((d) => {
            if (d.error && !d.done) { ui.fail(d.error); reject(new Error(d.error)); return; }
            ui.update(20 + (d.percent || 0) * 0.8, d.stage || 'Procesando…');
            if (d.done) {
              if (d.error) { ui.fail(d.error); reject(new Error(d.error)); return; }
              ui.done('Completado');
              onDone(d, id);
              resolve();
            } else {
              setTimeout(tick, 350);
            }
          })
          .catch(() => {
            misses++;
            if (misses > 20) { ui.fail('Se perdió la conexión con el servidor'); reject(new Error('timeout')); }
            else setTimeout(tick, 600);
          });
      };
      setTimeout(tick, 250);
    });
  }

  /* ------------------------------------------------------------------ */
  /* FMLDescompacter                                                     */
  /* ------------------------------------------------------------------ */
  const fmlUi = makeJobUI('fml');
  const fmlLogEl = $('fmlLog');
  let fmlBusy = false;
  fmlUi.onCancel = () => setFmlBusy(false);

  let fmlSelectedFile = null;

  function getFmlFile() {
    return fmlSelectedFile;
  }

  function setFmlSelected(file) {
    fmlSelectedFile = file || null;
    if ($('fmlFileName')) {
      $('fmlFileName').textContent = fmlSelectedFile
        ? `${fmlSelectedFile.name} · ${formatBytes(fmlSelectedFile.size)}`
        : 'Selecciona un .FML o .FMP';
    }
    if ($('fmlResultCard')) $('fmlResultCard').classList.add('hidden');
  }

  function logFml(line) {
    if (!fmlLogEl) return;
    if (fmlLogEl.textContent === 'Esperando acción…') fmlLogEl.textContent = '';
    const t = new Date().toLocaleTimeString();
    fmlLogEl.textContent += `[${t}] ${line}\n`;
    fmlLogEl.scrollTop = fmlLogEl.scrollHeight;
  }

  function setFmlBusy(busy) {
    fmlBusy = busy;
    ['fmlInspectBtn', 'fmlOptimizeBtn', 'toFmpBtn', 'toFmlBtn'].forEach((id) => {
      const b = $(id); if (b) b.disabled = busy;
    });
  }

  function showFmlResult(name, downloadId) {
    const box = $('fmlResult');
    const card = $('fmlResultCard');
    if (!box || !card) return;
    card.classList.remove('hidden');
    box.innerHTML = '';
    const info = document.createElement('p');
    info.className = 'muted small';
    info.textContent = name;
    const btn = document.createElement('button');
    btn.className = 'btn primary';
    btn.textContent = 'Descargar ' + name;
    btn.addEventListener('click', () => {
      downloadJob(downloadId, name)
        .then((size) => downloadLog(name, size, logFml))
        .catch((e) => logFml('Error descargando: ' + e.message));
    });
    box.appendChild(info);
    box.appendChild(btn);
    box.appendChild(makeDownloadLink(API_BASE + '/api/job/download?id=' + encodeURIComponent(downloadId), name));
  }

  bindPicker('fmlDrop', 'fmlFile', (files) => setFmlSelected(files[0]), (f) => ['fml', 'fmp'].includes(fileExt(f.name)));
  if ($('fmlClearLog')) $('fmlClearLog').addEventListener('click', () => { fmlLogEl.textContent = 'Esperando acción…'; });

  if ($('fmlInspectBtn')) $('fmlInspectBtn').addEventListener('click', async () => {
    const file = getFmlFile();
    if (!file) { alert('Selecciona un .FML o .FMP primero.'); return; }
    if (fmlBusy) return;
    setFmlBusy(true);
    logFml(`Inspeccionando ${file.name} (${formatBytes(file.size)})…`);
    try {
      const bytes = await readFile(file);
      const res = await fetch(API_BASE + '/api/fml/inspect?name=' + encodeURIComponent(file.name), {
        method: 'POST', headers: { 'Content-Type': 'application/octet-stream' }, body: bytes,
      });
      const data = await res.json();
      if (!res.ok) throw new Error(data.error || 'Error desconocido');
      fmlLogEl.textContent = '';
      logFml('Inspección completada.');
      const card = $('fmlResultCard');
      const box = $('fmlResult');
      card.classList.remove('hidden');
      box.innerHTML = '';
      const pre = document.createElement('pre');
      pre.className = 'jsonview';
      pre.textContent = JSON.stringify(data.info, null, 2);
      box.appendChild(pre);
    } catch (e) {
      logFml('Error: ' + e.message);
    } finally {
      setFmlBusy(false);
    }
  });

  function fmlJobRequest(kind) {
    const file = getFmlFile();
    if (!file) { alert('Selecciona un archivo primero.'); return; }
    if (fmlBusy) return;
    const ext = file.name.toLowerCase().split('.').pop();
    if (kind === 'to-fmp' && ext !== 'fml') { alert('Para convertir a FMP selecciona un archivo .FML.'); return; }
    if (kind === 'to-fml' && ext !== 'fmp') { alert('Para convertir a FML selecciona un archivo .FMP.'); return; }

    setFmlBusy(true);
    $('fmlResultCard').classList.add('hidden');
    let url, label;
    if (kind === 'optimize') { url = '/api/fml/optimize?name=' + encodeURIComponent(file.name); label = 'Optimizar'; }
    else { url = '/api/fml/convert?name=' + encodeURIComponent(file.name) + '&to=' + (kind === 'to-fmp' ? 'fmp' : 'fml'); label = 'Convertir'; }

    logFml(`${label}: ${file.name}…`);
    runFileJob({
      url, file, ui: fmlUi,
      log: logFml,
      onDone: (d, id) => {
        logFml(`Listo: ${d.out_name}`);
        showFmlResult(d.out_name, id);
        setFmlBusy(false);
      },
      onError: (err) => { logFml('Error: ' + err.message); setFmlBusy(false); },
    });
  }

  if ($('fmlOptimizeBtn')) $('fmlOptimizeBtn').addEventListener('click', () => fmlJobRequest('optimize'));
  if ($('toFmpBtn')) $('toFmpBtn').addEventListener('click', () => fmlJobRequest('to-fmp'));
  if ($('toFmlBtn')) $('toFmlBtn').addEventListener('click', () => fmlJobRequest('to-fml'));

  /* ------------------------------------------------------------------ */
  /* Spritemap to Funky                                                  */
  /* ------------------------------------------------------------------ */
  const pkUi = makeJobUI('pk');
  const pkLogEl = $('pkLog');
  let pkSession = null;
  let pkFiles = [];
  let pkAnims = [];
  let pkBusy = false;
  pkUi.onCancel = () => { pkBusy = false; setPkBusy(false); };

  function logPk(line) {
    if (!pkLogEl) return;
    if (pkLogEl.textContent === 'Esperando acción…') pkLogEl.textContent = '';
    const t = new Date().toLocaleTimeString();
    pkLogEl.textContent += `[${t}] ${line}\n`;
    pkLogEl.scrollTop = pkLogEl.scrollHeight;
  }

  function setPkBusy(busy) {
    pkBusy = busy;
    ['pkBuild', 'pkScan', 'pkClear', 'pkAll', 'pkNone'].forEach((id) => {
      const b = $(id); if (b) b.disabled = busy;
    });
  }

  function renderPkList() {
    const list = $('pkList');
    if (!list) return;
    list.innerHTML = '';
    pkFiles.forEach((name) => {
      const row = document.createElement('div');
      row.className = 'file-row';
      const label = document.createElement('span');
      label.textContent = name;
      label.title = name;
      const rm = document.createElement('button');
      rm.className = 'file-remove';
      rm.textContent = '✕';
      rm.title = 'Quitar';
      rm.addEventListener('click', () => removePkFile(name));
      row.appendChild(label);
      row.appendChild(rm);
      list.appendChild(row);
    });
    const count = $('pkCount');
    if (count) count.textContent = pkFiles.length + (pkFiles.length === 1 ? ' archivo' : ' archivos');
    const title = $('pkDropTitle');
    if (title) {
      title.textContent = pkFiles.length
        ? 'Agrega más archivos (uno por uno)'
        : 'Agrega los archivos del spritemap';
    }
  }

  function setChip(id, ok) {
    const el = $(id);
    if (!el) return;
    el.classList.toggle('ok', !!ok);
    el.classList.toggle('off', !ok);
  }

  function resetScan() {
    pkAnims = [];
    setChip('chipAnim', false);
    setChip('chipAtlas', false);
    setChip('chipPng', false);
    setChip('chipXml', false);
    const wrap = $('pkPreviewWrap');
    if (wrap) wrap.classList.add('hidden');
    const list = $('pkAnims');
    if (list) {
      list.innerHTML = '';
      const p = document.createElement('p');
      p.className = 'muted small';
      p.textContent = 'Pulsa Analizar para detectar las animaciones del proyecto.';
      list.appendChild(p);
    }
  }

  function ensureSession() {
    if (pkSession) return Promise.resolve(pkSession);
    return fetch(API_BASE + '/api/spritemap/new', { method: 'POST' })
      .then((r) => r.json())
      .then((d) => {
        if (!d.id) throw new Error(d.error || 'No se pudo crear la sesión');
        pkSession = d.id;
        pkFiles = d.files || [];
        renderPkList();
        return pkSession;
      });
  }

  function addPkFiles(files) {
    if (!files || !files.length) return;
    ensureSession().then((sid) => {
      const arr = Array.from(files);
      logPk(`Agregando ${arr.length} archivo(s)…`);
      let chain = Promise.resolve();
      arr.forEach((file, idx) => {
        chain = chain.then(() => new Promise((resolve) => {
          const xhr = new XMLHttpRequest();
          xhr.open('POST', API_BASE + '/api/spritemap/add?id=' + encodeURIComponent(sid) + '&name=' + encodeURIComponent(file.name));
          xhr.setRequestHeader('Content-Type', 'application/octet-stream');
          xhr.onload = () => {
            let d = {};
            try { d = JSON.parse(xhr.responseText); } catch (_) {}
            if (xhr.status >= 200 && xhr.status < 300) {
              pkFiles = d.files || pkFiles;
              renderPkList();
              logPk(`Agregado (${idx + 1}/${arr.length}): ${file.name}`);
            } else {
              logPk(`Error con ${file.name}: ${d.error || ('HTTP ' + xhr.status)}`);
            }
            resolve();
          };
          xhr.onerror = () => { logPk(`Error de red con ${file.name}`); resolve(); };
          readFile(file).then((b) => xhr.send(b)).catch((e) => { logPk(e.message); resolve(); });
        }));
      });
      chain.then(() => {
        logPk(`Listo. ${pkFiles.length} archivo(s) en la sesión.`);
        scanPk();
      });
    }).catch((e) => logPk('Error creando sesión: ' + e.message));
  }

  function removePkFile(name) {
    if (!pkSession) return;
    fetch(API_BASE + '/api/spritemap/remove?id=' + encodeURIComponent(pkSession) + '&name=' + encodeURIComponent(name), { method: 'POST' })
      .then((r) => r.json())
      .then((d) => { pkFiles = d.files || []; renderPkList(); scanPk(); })
      .catch((e) => logPk('Error quitando archivo: ' + e.message));
  }

  function renderAnims(anims) {
    const list = $('pkAnims');
    if (!list) return;
    list.innerHTML = '';
    if (!anims || !anims.length) {
      const p = document.createElement('p');
      p.className = 'muted small';
      p.textContent = 'No se detectaron animaciones. Revisa que Animation.json y spritemap1.json estén en la lista.';
      list.appendChild(p);
      return;
    }
    anims.forEach((anim, i) => {
      const row = document.createElement('label');
      row.className = 'anim-item';
      const cb = document.createElement('input');
      cb.type = 'checkbox';
      cb.checked = true;
      cb.dataset.index = String(i);
      const main = document.createElement('span');
      main.className = 'anim-name';
      main.textContent = anim.name || anim.source || ('Animación ' + (i + 1));
      const meta = document.createElement('span');
      meta.className = 'anim-meta';
      meta.textContent = [anim.source, anim.indices ? 'indices ' + anim.indices : ''].filter(Boolean).join(' · ');
      row.appendChild(cb);
      const col = document.createElement('span');
      col.className = 'anim-col';
      col.appendChild(main);
      if (meta.textContent) col.appendChild(meta);
      row.appendChild(col);
      list.appendChild(row);
    });
  }

  function scanPk() {
    if (!pkSession) { resetScan(); return Promise.resolve(); }
    logPk('Analizando proyecto…');
    return fetch(API_BASE + '/api/spritemap/scan?id=' + encodeURIComponent(pkSession))
      .then((r) => r.json())
      .then((d) => {
        if (d.error) throw new Error(d.error);
        setChip('chipAnim', d.has_animation);
        setChip('chipAtlas', d.has_atlas);
        setChip('chipPng', d.has_png);
        setChip('chipXml', d.paths && (!!d.paths.xml || !!d.paths.anims_json));
        pkAnims = d.anims || [];
        renderAnims(pkAnims);

        const wrap = $('pkPreviewWrap');
        const img = $('pkPreview');
        const info = $('pkPreviewInfo');
        if (d.atlas_png && wrap && img) {
          wrap.classList.remove('hidden');
          img.src = API_BASE + '/api/spritemap/atlas?id=' + encodeURIComponent(pkSession) + '&t=' + Date.now();
          img.onload = () => {
            if (info) info.textContent = `atlas.png · ${img.naturalWidth}×${img.naturalHeight}`;
          };
        } else if (wrap) {
          wrap.classList.add('hidden');
        }

        if (!d.has_animation) logPk('Falta Animation.json.');
        else if (!d.has_atlas) logPk('Falta spritemap1.json.');
        else if (!d.has_png) logPk('Falta el PNG del atlas.');
        else logPk(`${pkAnims.length} animación(es) detectada(s).`);
        return d;
      })
      .catch((e) => { logPk('Error analizando: ' + e.message); resetScan(); });
  }

  bindPicker(
    'pkDrop',
    'pkFiles',
    (files) => addPkFiles(files),
    (f) => ['json', 'png', 'xml', 'zip'].includes(fileExt(f.name))
  );
  if ($('pkClear')) $('pkClear').addEventListener('click', () => {
    if (!pkSession) { pkFiles = []; renderPkList(); resetScan(); return; }
    fetch(API_BASE + '/api/spritemap/clear?id=' + encodeURIComponent(pkSession), { method: 'POST' })
      .then((r) => r.json())
      .then((d) => { pkFiles = d.files || []; renderPkList(); resetScan(); logPk('Lista vaciada.'); })
      .catch((e) => logPk('Error: ' + e.message));
  });
  if ($('pkScan')) $('pkScan').addEventListener('click', () => {
    if (!pkSession) { alert('Agrega archivos primero.'); return; }
    scanPk();
  });
  if ($('pkAll')) $('pkAll').addEventListener('click', () => {
    document.querySelectorAll('#pkAnims input[type=checkbox]').forEach((cb) => { cb.checked = true; });
  });
  if ($('pkNone')) $('pkNone').addEventListener('click', () => {
    document.querySelectorAll('#pkAnims input[type=checkbox]').forEach((cb) => { cb.checked = false; });
  });

  function selectedAnims() {
    const result = [];
    document.querySelectorAll('#pkAnims input[type=checkbox]').forEach((cb) => {
      if (cb.checked) {
        const item = pkAnims[Number(cb.dataset.index)];
        if (item) result.push({ name: item.name, source: item.source, indices: item.indices || '' });
      }
    });
    return result;
  }

  if ($('pkBuild')) $('pkBuild').addEventListener('click', () => {
    if (pkBusy) return;
    if (!pkSession || !pkFiles.length) { alert('Agrega los archivos del spritemap primero.'); return; }
    const anims = selectedAnims();
    const exportFrames = $('pkFrames').checked;
    const exportAse = $('pkAse').checked;
    if (!exportFrames && !exportAse) { alert('Activa al menos una salida (PNG o .ase).'); return; }

    setPkBusy(true);
    $('pkResultCard').classList.add('hidden');
    logPk(`Exportando ${anims.length ? anims.length + ' animación(es)' : 'el símbolo principal y todos los símbolos'}…`);
    pkUi.start();
    pkUi.update(3, 'Preparando exportación…');

    fetch(API_BASE + '/api/spritemap/export?id=' + encodeURIComponent(pkSession), {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({
        anims,
        export_frames: exportFrames,
        export_ase: exportAse,
        aseprite_path: $('pkAseprite').value || '',
        name: $('pkName').value || 'spritemap_funky',
      }),
    })
      .then((r) => r.json().then((d) => ({ ok: r.ok, d })))
      .then(({ ok, d }) => {
        if (!ok || !d.id) throw new Error(d.error || 'No se pudo iniciar la exportación');
        return pollJob(d.id, pkUi, (status, id) => {
          const box = $('pkResult');
          const card = $('pkResultCard');
          card.classList.remove('hidden');
          box.innerHTML = '';
          const info = document.createElement('p');
          info.className = 'muted small';
          info.textContent = status.out_name;
          const btn = document.createElement('button');
          btn.className = 'btn primary';
          btn.textContent = 'Descargar ' + status.out_name;
          btn.addEventListener('click', () => {
            downloadJob(id, status.out_name)
              .then((size) => downloadLog(status.out_name, size, logPk))
              .catch((e) => logPk('Error descargando: ' + e.message));
          });
          box.appendChild(info);
          box.appendChild(btn);
          box.appendChild(makeDownloadLink(API_BASE + '/api/job/download?id=' + encodeURIComponent(id), status.out_name));
          logPk('Listo: ' + status.out_name);
          setPkBusy(false);
        });
      })
      .catch((e) => { pkUi.fail(e.message); logPk('Error: ' + e.message); setPkBusy(false); });
  });

  /* ------------------------------------------------------------------ */
  /* Funkier Pacher                                                      */
  /* ------------------------------------------------------------------ */
  const fpUi = makeJobUI('fp');
  const fpLogEl = $('fpLog');
  let fpSession = null;
  let fpFiles = [];
  let fpMode = 'zip';
  let fpBusy = false;
  fpUi.onCancel = () => setFpBusy(false);

  const FP_TITLES = {
    zip: 'fpZipName',
    image: 'fpImageName',
    data: 'fpDataName',
    sprite_frames: 'fpTresName',
    godot_image: 'fpGodotImageName',
    godot_zip: 'fpGodotZipName',
  };
  const FP_DEFAULT_TITLES = {
    fpZipName: 'Selecciona un ZIP de frames',
    fpImageName: 'Selecciona la imagen del atlas',
    fpDataName: 'Selecciona los datos del atlas',
    fpTresName: 'Selecciona el SpriteFrames (.tres/.res)',
    fpGodotImageName: 'Imagen del atlas del SpriteFrames',
    fpGodotZipName: '…o un ZIP con .tres/.res + imágenes',
  };

  function emptyFpRoles() {
    return { zip: '', image: '', data: '', sprite_frames: '', godot_image: '', godot_zip: '' };
  }
  let fpRoles = emptyFpRoles();

  function logFp(line) {
    if (!fpLogEl) return;
    if (fpLogEl.textContent === 'Esperando acción…') fpLogEl.textContent = '';
    const t = new Date().toLocaleTimeString();
    fpLogEl.textContent += `[${t}] ${line}\n`;
    fpLogEl.scrollTop = fpLogEl.scrollHeight;
  }

  function setFpBusy(busy) {
    fpBusy = busy;
    ['fpBuild', 'fpClear'].forEach((id) => {
      const b = $(id); if (b) b.disabled = busy;
    });
  }

  function resetFpTitles() {
    Object.entries(FP_DEFAULT_TITLES).forEach(([id, text]) => {
      const el = $(id); if (el) el.textContent = text;
    });
    Object.entries(FP_TITLES).forEach(([role, id]) => {
      if (fpRoles[role]) {
        const el = $(id); if (el) el.textContent = fpRoles[role];
      }
    });
  }

  function setFpMode(mode) {
    fpMode = ['zip', 'atlas', 'godot'].includes(mode) ? mode : 'zip';
    document.querySelectorAll('#fpModes .tab').forEach((t) => {
      t.classList.toggle('active', t.dataset.pmode === fpMode);
    });
    const panels = { zip: 'fpModeZip', atlas: 'fpModeAtlas', godot: 'fpModeGodot' };
    Object.entries(panels).forEach(([key, id]) => {
      const el = $(id); if (el) el.classList.toggle('hidden', key !== fpMode);
    });
  }

  function renderFpList() {
    const list = $('fpList');
    if (!list) return;
    list.innerHTML = '';
    fpFiles.forEach((name) => {
      const row = document.createElement('div');
      row.className = 'file-row';
      const label = document.createElement('span');
      label.textContent = name;
      label.title = name;
      const rm = document.createElement('button');
      rm.className = 'file-remove';
      rm.textContent = '✕';
      rm.title = 'Quitar';
      rm.addEventListener('click', () => removeFpFile(name));
      row.appendChild(label);
      row.appendChild(rm);
      list.appendChild(row);
    });
    const count = $('fpCount');
    if (count) count.textContent = fpFiles.length + (fpFiles.length === 1 ? ' archivo' : ' archivos');
  }

  function ensureFpSession() {
    if (fpSession) return Promise.resolve(fpSession);
    return fetch(API_BASE + '/api/packer/new', { method: 'POST' })
      .then((r) => r.json())
      .then((d) => {
        if (!d.id) throw new Error(d.error || 'No se pudo crear la sesión');
        fpSession = d.id;
        fpFiles = d.files || [];
        renderFpList();
        return fpSession;
      });
  }

  function addFpFile(file, role, titleId) {
    if (!file) return;
    ensureFpSession().then((sid) => {
      logFp(`Subiendo ${file.name} (${formatBytes(file.size)})…`);
      const xhr = new XMLHttpRequest();
      xhr.open('POST', API_BASE + '/api/packer/add?id=' + encodeURIComponent(sid) + '&name=' + encodeURIComponent(file.name));
      xhr.setRequestHeader('Content-Type', 'application/octet-stream');
      xhr.onload = () => {
        let d = {};
        try { d = JSON.parse(xhr.responseText); } catch (_) {}
        if (xhr.status >= 200 && xhr.status < 300) {
          fpFiles = d.files || fpFiles;
          fpRoles[role] = file.name;
          renderFpList();
          const title = $(titleId);
          if (title) title.textContent = `${file.name} · ${formatBytes(file.size)}`;
          logFp(`Agregado: ${file.name}`);
        } else {
          const msg = d.error || ('HTTP ' + xhr.status);
          logFp(`Error con ${file.name}: ${msg}`);
          alert(msg);
        }
      };
      xhr.onerror = () => {
        logFp(`Error de red con ${file.name}`);
        alert('Error de red al subir el archivo.');
      };
      readFile(file)
        .then((b) => xhr.send(b))
        .catch((e) => { logFp(e.message); alert(e.message); });
    }).catch((e) => { logFp('Error creando sesión: ' + e.message); alert(e.message); });
  }

  function removeFpFile(name) {
    const finish = (files) => {
      fpFiles = files || [];
      Object.keys(fpRoles).forEach((k) => { if (fpRoles[k] === name) fpRoles[k] = ''; });
      resetFpTitles();
      renderFpList();
      logFp(`Quitado: ${name}`);
    };
    if (!fpSession) { finish(fpFiles.filter((f) => f !== name)); return; }
    fetch(API_BASE + '/api/packer/remove?id=' + encodeURIComponent(fpSession) + '&name=' + encodeURIComponent(name), { method: 'POST' })
      .then((r) => r.json())
      .then((d) => finish(d.files))
      .catch((e) => logFp('Error quitando archivo: ' + e.message));
  }

  const fpIsImage = (f) => ['png', 'jpg', 'jpeg', 'webp'].includes(fileExt(f.name));
  const fpIsZip = (f) => fileExt(f.name) === 'zip';
  const fpIsData = (f) => ['xml', 'json', 'plist', 'atlas', 'fnt', 'txt'].includes(fileExt(f.name));
  const fpIsTres = (f) => ['tres', 'res'].includes(fileExt(f.name));

  bindPicker('fpZipDrop', 'fpZipInput', (files) => addFpFile(files[0], 'zip', 'fpZipName'), fpIsZip);
  bindPicker('fpImageDrop', 'fpImageInput', (files) => addFpFile(files[0], 'image', 'fpImageName'), fpIsImage);
  bindPicker('fpDataDrop', 'fpDataInput', (files) => addFpFile(files[0], 'data', 'fpDataName'), fpIsData);
  bindPicker('fpTresDrop', 'fpTresInput', (files) => addFpFile(files[0], 'sprite_frames', 'fpTresName'), fpIsTres);
  bindPicker('fpGodotImageDrop', 'fpGodotImageInput', (files) => addFpFile(files[0], 'godot_image', 'fpGodotImageName'), fpIsImage);
  bindPicker('fpGodotZipDrop', 'fpGodotZipInput', (files) => addFpFile(files[0], 'godot_zip', 'fpGodotZipName'), fpIsZip);

  document.querySelectorAll('#fpModes .tab').forEach((tab) => {
    tab.addEventListener('click', () => setFpMode(tab.dataset.pmode));
  });
  setFpMode('zip');

  if ($('fpScale')) {
    $('fpScale').addEventListener('input', () => {
      if ($('fpScaleOut')) $('fpScaleOut').textContent = Number($('fpScale').value).toFixed(2) + '×';
    });
  }

  if ($('fpClear')) $('fpClear').addEventListener('click', () => {
    const finish = (files) => {
      fpFiles = files || [];
      fpRoles = emptyFpRoles();
      resetFpTitles();
      renderFpList();
      logFp('Lista vaciada.');
    };
    if (!fpSession) { finish([]); return; }
    fetch(API_BASE + '/api/packer/clear?id=' + encodeURIComponent(fpSession), { method: 'POST' })
      .then((r) => r.json())
      .then((d) => finish(d.files))
      .catch((e) => logFp('Error vaciando la lista: ' + e.message));
  });

  if ($('fpBuild')) $('fpBuild').addEventListener('click', () => {
    if (fpBusy) return;
    if (!fpSession || !fpFiles.length) { alert('Agrega archivos primero.'); return; }

    const payload = {
      mode: fpMode,
      scale: Number($('fpScale') ? $('fpScale').value : 1) || 1,
      remove_duplicates: $('fpDedup') ? $('fpDedup').checked : false,
      name: $('fpName') ? $('fpName').value : '',
      zip: '',
      image: '',
      data: '',
      sprite_frames: '',
    };

    if (fpMode === 'zip') {
      payload.zip = fpRoles.zip;
      if (!payload.zip) { alert('Selecciona un ZIP de frames en el recuadro superior.'); return; }
    } else if (fpMode === 'atlas') {
      payload.image = fpRoles.image;
      payload.data = fpRoles.data;
      if (!payload.image || !payload.data) {
        alert('Selecciona la imagen y los datos del atlas.');
        return;
      }
    } else {
      if (fpRoles.godot_zip) {
        payload.zip = fpRoles.godot_zip;
      } else {
        payload.sprite_frames = fpRoles.sprite_frames;
        payload.image = fpRoles.godot_image;
        if (!payload.sprite_frames || !payload.image) {
          alert('Selecciona el .tres/.res y su imagen, o un ZIP completo.');
          return;
        }
      }
    }

    setFpBusy(true);
    $('fpResultCard').classList.add('hidden');
    logFp(`Empaquetando en modo ${fpMode}…`);
    fpUi.start();
    fpUi.update(3, 'Preparando empaquetado…');

    fetch(API_BASE + '/api/packer/export?id=' + encodeURIComponent(fpSession), {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(payload),
    })
      .then((r) => r.json().then((d) => ({ ok: r.ok, d })))
      .then(({ ok, d }) => {
        if (!ok || !d.id) throw new Error(d.error || 'No se pudo iniciar el empaquetado');
        return pollJob(d.id, fpUi, (status, id) => {
          const box = $('fpResult');
          const card = $('fpResultCard');
          card.classList.remove('hidden');
          box.innerHTML = '';
          const info = document.createElement('p');
          info.className = 'muted small';
          info.textContent = status.out_name;
          const btn = document.createElement('button');
          btn.className = 'btn primary';
          btn.textContent = 'Descargar ' + status.out_name;
          btn.addEventListener('click', () => {
            downloadJob(id, status.out_name)
              .then((size) => downloadLog(status.out_name, size, logFp))
              .catch((e) => logFp('Error descargando: ' + e.message));
          });
          box.appendChild(info);
          box.appendChild(btn);
          box.appendChild(makeDownloadLink(API_BASE + '/api/job/download?id=' + encodeURIComponent(id), status.out_name));
          logFp('Listo: ' + status.out_name);
          setFpBusy(false);
        });
      })
      .catch((e) => { fpUi.fail(e.message); logFp('Error: ' + e.message); setFpBusy(false); });
  });

  /* ------------------------------------------------------------------ */
  /* Main info                                                           */
  /* ------------------------------------------------------------------ */
  fetch(API_BASE + '/api/info')
    .then((r) => r.json())
    .then((d) => {
      if (d.app && $('mainDesc')) $('mainDesc').textContent = d.app.description;
      if (d.app && $('versionBadge')) $('versionBadge').textContent = 'v' + d.app.version;
    })
    .catch(() => {});
})();
