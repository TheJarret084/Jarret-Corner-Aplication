/* Jarret Corner Tools - frontend controller (Rust backend) */
(function () {
  'use strict';

  // Si la página la sirve el backend local (127.0.0.1:PUERTO), usa rutas
  // relativas. Si Tauri carga los assets embebidos, apunta al servidor Rust.
  const isLocalBackend = (location.hostname === '127.0.0.1' || location.hostname === 'localhost') && location.port !== '';
  const API_BASE = isLocalBackend ? '' : 'http://127.0.0.1:8765';
  const $ = (id) => document.getElementById(id);

  /* ------------------------------------------------------------------ */
  /* Router                                                              */
  /* ------------------------------------------------------------------ */
  const VIEWS = { '/': 'view-main', '/fml': 'view-fml', '/spritemap': 'view-spritemap' };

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

  function downloadJob(id, name) {
    return fetch(API_BASE + '/api/job/download?id=' + encodeURIComponent(id))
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

  function getFmlFile() {
    const input = $('fmlFile');
    return input && input.files ? input.files[0] : null;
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
        .then((size) => logFml(`Descargado: ${name} (${formatBytes(size)})`))
        .catch((e) => logFml('Error descargando: ' + e.message));
    });
    const link = document.createElement('a');
    link.className = 'btn ghost';
    link.textContent = 'Abrir enlace directo';
    link.href = API_BASE + '/api/job/download?id=' + encodeURIComponent(downloadId);
    link.download = name;
    box.appendChild(info);
    box.appendChild(btn);
    box.appendChild(link);
  }

  if ($('fmlFile')) {
    $('fmlFile').addEventListener('change', () => {
      const f = getFmlFile();
      $('fmlFileName').textContent = f ? `${f.name} · ${formatBytes(f.size)}` : 'Selecciona un .FML o .FMP';
      if ($('fmlResultCard')) $('fmlResultCard').classList.add('hidden');
    });
  }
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

  if ($('pkFiles')) {
    $('pkFiles').addEventListener('change', (e) => {
      addPkFiles(e.target.files);
      e.target.value = '';
    });
  }
  if ($('pkDrop')) {
    $('pkDrop').addEventListener('dragover', (e) => { e.preventDefault(); $('pkDrop').classList.add('over'); });
    $('pkDrop').addEventListener('dragleave', () => $('pkDrop').classList.remove('over'));
    $('pkDrop').addEventListener('drop', (e) => {
      e.preventDefault();
      $('pkDrop').classList.remove('over');
      addPkFiles(e.dataTransfer.files);
    });
  }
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
              .then((size) => logPk(`Descargado ${status.out_name} (${formatBytes(size)})`))
              .catch((e) => logPk('Error descargando: ' + e.message));
          });
          const link = document.createElement('a');
          link.className = 'btn ghost';
          link.textContent = 'Abrir enlace directo';
          link.href = API_BASE + '/api/job/download?id=' + encodeURIComponent(id);
          link.download = status.out_name;
          box.appendChild(info);
          box.appendChild(btn);
          box.appendChild(link);
          logPk('Listo: ' + status.out_name);
          setPkBusy(false);
        });
      })
      .catch((e) => { pkUi.fail(e.message); logPk('Error: ' + e.message); setPkBusy(false); });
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
