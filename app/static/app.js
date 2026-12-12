const $ = (id) => document.getElementById(id);
const API_BASE = (location.port === '8765' || location.port === '8000') ? '' : 'http://127.0.0.1:8765';

function showView(name) {
  document.querySelectorAll('.view').forEach(v => v.classList.add('hidden'));
  document.querySelectorAll('.nav-btn').forEach(b => b.classList.toggle('active', b.dataset.view === name));
  const el = $(`view-${name}`);
  if (el) el.classList.remove('hidden');
}

document.querySelectorAll('.nav-btn').forEach(btn => {
  btn.addEventListener('click', () => showView(btn.dataset.view));
});

function logLine(msg, reset = false) {
  const el = $('log');
  if (reset) el.textContent = '';
  el.textContent += msg + '\n';
  el.scrollTop = el.scrollHeight;
}

function setLog(lines, reset = true) {
  const el = $('log');
  el.textContent = reset ? '' : el.textContent;
  for (const line of lines) el.textContent += line + '\n';
  el.scrollTop = el.scrollHeight;
}

function downloadBytes(bytes, filename, mime) {
  const blob = new Blob([bytes], { type: mime || 'application/octet-stream' });
  const a = document.createElement('a');
  a.href = URL.createObjectURL(blob);
  a.download = filename;
  document.body.appendChild(a);
  a.click();
  a.remove();
  setTimeout(() => URL.revokeObjectURL(a.href), 1000);
}

function bytesToBase64(bytes) {
  let binary = '';
  const chunk = 0x8000;
  for (let i = 0; i < bytes.length; i += chunk) {
    binary += String.fromCharCode(...bytes.subarray(i, i + chunk));
  }
  return btoa(binary);
}

function base64ToBytes(b64) {
  const binary = atob(b64);
  const bytes = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i++) bytes[i] = binary.charCodeAt(i);
  return bytes;
}

async function readFileAsUint8(file) {
  const buf = await file.arrayBuffer();
  return new Uint8Array(buf);
}

async function loadInfo() {
  try {
    const res = await fetch(API_BASE + '/api/info');
    const info = await res.json();
    $('app-info').textContent = `${info.app.name} v${info.app.version} — ${info.app.description}`;
    const list = $('project-list');
    list.innerHTML = '';
    for (const p of info.projects) {
      const li = document.createElement('li');
      li.innerHTML = `<span class="title">${p.title}</span><span class="desc">${p.description}</span>`;
      list.appendChild(li);
    }
  } catch (e) {
    $('app-info').textContent = 'No se pudo cargar la info de la app.';
  }
}

async function extractFnmm() {
  const file = $('fnmmFile').files[0];
  const out = $('extractOut');
  out.innerHTML = '';
  if (!file) { alert('Selecciona un archivo .FNMM'); return; }

  const btn = $('extractBtn');
  btn.disabled = true;
  logLine('Iniciando extracción...', true);
  try {
    const bytes = await readFileAsUint8(file);
    logLine(`Enviando ${file.name} (${bytes.length} bytes) al core Rust...`);
    const res = await fetch(API_BASE + '/api/fnmm/extract?name=' + encodeURIComponent(file.name), {
      method: 'POST',
      headers: { 'Content-Type': 'application/octet-stream' },
      body: bytes
    });
    const data = await res.json();
    if (!res.ok) throw new Error(data.error || 'Error desconocido');
    setLog(data.logs, true);
    const zipBytes = base64ToBytes(data.zip_base64);
    const outName = file.name.replace(/\.fnmm$/i, '') + '_sprites.zip';
    const a = document.createElement('a');
    a.href = '#';
    a.textContent = `Descargar ${outName} (${data.png_count} PNGs)`;
    a.addEventListener('click', (e) => { e.preventDefault(); downloadBytes(zipBytes, outName, 'application/zip'); });
    out.innerHTML = '';
    out.appendChild(a);
    // auto-download
    downloadBytes(zipBytes, outName, 'application/zip');
  } catch (e) {
    logLine('ERROR: ' + e.message);
    out.textContent = 'Error: ' + e.message;
  } finally {
    btn.disabled = false;
  }
}

async function rebuildFnmm() {
  const original = $('fnmmFile').files[0];
  const optimized = $('optZipFile').files[0];
  const out = $('rebuildOut');
  out.innerHTML = '';
  if (!original || !optimized) { alert('Selecciona el .FNMM original y el ZIP optimizado'); return; }

  const btn = $('rebuildBtn');
  btn.disabled = true;
  logLine('Cargando archivos...', true);
  try {
    const [origBytes, optBytes] = await Promise.all([readFileAsUint8(original), readFileAsUint8(optimized)]);
    logLine(`FNMM original: ${origBytes.length} bytes`);
    logLine(`ZIP optimizado: ${optBytes.length} bytes`);
    logLine('Reconstruyendo en el core Rust...');

    const res = await fetch(API_BASE + '/api/fnmm/rebuild', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({
        original_fnmm_base64: bytesToBase64(origBytes),
        optimized_zip_base64: bytesToBase64(optBytes),
        original_name: original.name,
        optimized_name: optimized.name
      })
    });
    const data = await res.json();
    if (!res.ok) throw new Error(data.error || 'Error desconocido');
    setLog(data.logs, true);
    const fnmmBytes = base64ToBytes(data.fnmm_base64);
    const outName = (optimized.name.replace(/_sprites\.zip$/i, '') || original.name.replace(/\.fnmm$/i, '')) + '_OPT.FNMM';
    const a = document.createElement('a');
    a.href = '#';
    a.textContent = `Descargar ${outName} (reemplazados: ${data.replaced}, conservados: ${data.kept})`;
    a.addEventListener('click', (e) => { e.preventDefault(); downloadBytes(fnmmBytes, outName, 'application/octet-stream'); });
    out.innerHTML = '';
    out.appendChild(a);
    downloadBytes(fnmmBytes, outName, 'application/octet-stream');
  } catch (e) {
    logLine('ERROR: ' + e.message);
    out.textContent = 'Error: ' + e.message;
  } finally {
    btn.disabled = false;
  }
}

$('extractBtn').addEventListener('click', extractFnmm);
$('rebuildBtn').addEventListener('click', rebuildFnmm);
loadInfo();
if (location.pathname.startsWith('/fnmm')) showView('fnmm');


function logLineFml(msg, reset = false) {
  const el = $('fmlLog');
  if (reset) el.textContent = '';
  el.textContent += msg + '\n';
  el.scrollTop = el.scrollHeight;
}
function setFmlLog(lines, reset = true) {
  const el = $('fmlLog');
  el.textContent = reset ? '' : el.textContent;
  for (const line of lines) el.textContent += line + '\n';
  el.scrollTop = el.scrollHeight;
}
function getFmlFile() {
  const file = $('fmlFile').files[0];
  if (!file) { alert('Selecciona un archivo .FML o .FMP'); return null; }
  return file;
}

async function inspectFml() {
  const file = getFmlFile(); if (!file) return;
  const out = $('fmlOut'); out.innerHTML = '';
  const btn = $('fmlInspectBtn'); btn.disabled = true;
  logLineFml(`Inspeccionando ${file.name}...`, true);
  try {
    const bytes = await readFileAsUint8(file);
    const res = await fetch(API_BASE + '/api/fml/inspect?name=' + encodeURIComponent(file.name), {
      method: 'POST', headers: { 'Content-Type': 'application/octet-stream' }, body: bytes
    });
    const data = await res.json();
    if (!res.ok) throw new Error(data.error || 'Error desconocido');
    const info = data.info;
    const lines = [
      `Archivo: ${data.name}`,
      `Tipo: ${info.kind}`,
      `Entradas: ${info.entries}`,
      `PNGs: ${info.png_count} (${info.total_png_bytes} bytes)`,
      `Tiene música: ${info.has_music ? 'sí' : 'no'}`,
      `Tiene data.json: ${info.has_data ? 'sí' : 'no'}`,
      `Sprites (${info.sprites.length}): ${info.sprites.join(', ')}`
    ];
    setFmlLog(lines, true);
    out.textContent = `${info.kind} · ${info.png_count} PNGs · ${info.sprites.length} sprites · ${(info.total_png_bytes/1024/1024).toFixed(2)} MB en PNGs`;
  } catch (e) {
    logLineFml('ERROR: ' + e.message);
    out.textContent = 'Error: ' + e.message;
  } finally { btn.disabled = false; }
}

async function optimizeFml() {
  const file = getFmlFile(); if (!file) return;
  const name = file.name.toLowerCase();
  if (!name.endsWith('.fml') && !name.endsWith('.fmp')) { alert('Solo se aceptan archivos .FML o .FMP.'); return; }
  const out = $('fmlOut'); out.innerHTML = '';
  const btn = $('fmlOptimizeBtn'); btn.disabled = true;
  logLineFml(`Optimizando sprites de ${file.name}...`, true);
  try {
    const bytes = await readFileAsUint8(file);
    logLineFml(`Enviando ${bytes.length} bytes al core Rust...`);
    const res = await fetch(API_BASE + '/api/fml/optimize?name=' + encodeURIComponent(file.name), {
      method: 'POST', headers: { 'Content-Type': 'application/octet-stream' }, body: bytes
    });
    const data = await res.json();
    if (!res.ok) throw new Error(data.error || 'Error desconocido');
    setFmlLog(data.logs, true);
    const outBytes = base64ToBytes(data.out_base64);
    const saved = data.original_png_bytes - data.optimized_png_bytes;
    const pct = data.original_png_bytes > 0 ? ((saved / data.original_png_bytes) * 100).toFixed(2) : '0.00';
    const summary = `PNGs: ${data.png_count} | ${data.original_png_bytes} -> ${data.optimized_png_bytes} bytes (ahorro: ${saved} bytes, ${pct}%)`;
    logLineFml(summary, false);
    const a = document.createElement('a');
    a.href = '#';
    a.textContent = `Descargar ${data.out_name} (${pct}% menos en PNGs)`;
    a.addEventListener('click', (e) => { e.preventDefault(); downloadBytes(outBytes, data.out_name, 'application/octet-stream'); });
    out.innerHTML = '';
    out.appendChild(a);
    const p = document.createElement('div');
    p.className = 'muted small';
    p.style.marginTop = '8px';
    p.textContent = summary;
    out.appendChild(p);
    downloadBytes(outBytes, data.out_name, 'application/octet-stream');
  } catch (e) {
    logLineFml('ERROR: ' + e.message);
    out.textContent = 'Error: ' + e.message;
  } finally { btn.disabled = false; }
}

async function convertFml(to) {
  const file = getFmlFile(); if (!file) return;
  const name = file.name.toLowerCase();
  if (to === 'fmp' && !name.endsWith('.fml')) { alert('Para convertir a FMP, selecciona un archivo .FML'); return; }
  if (to === 'fml' && !name.endsWith('.fmp')) { alert('Para convertir a FML, selecciona un archivo .FMP'); return; }
  const out = $('fmlOut'); out.innerHTML = '';
  const btn = to === 'fmp' ? $('toFmpBtn') : $('toFmlBtn');
  btn.disabled = true;
  logLineFml(`Convirtiendo ${file.name} -> .${to}...`, true);
  try {
    const bytes = await readFileAsUint8(file);
    logLineFml(`Enviando ${bytes.length} bytes al core Rust...`);
    const res = await fetch(API_BASE + '/api/fml/convert?name=' + encodeURIComponent(file.name) + '&to=' + encodeURIComponent(to), {
      method: 'POST', headers: { 'Content-Type': 'application/octet-stream' }, body: bytes
    });
    const data = await res.json();
    if (!res.ok) throw new Error(data.error || 'Error desconocido');
    setFmlLog(data.logs, true);
    const outBytes = base64ToBytes(data.out_base64);
    const a = document.createElement('a');
    a.href = '#';
    a.textContent = `Descargar ${data.out_name}`;
    a.addEventListener('click', (e) => { e.preventDefault(); downloadBytes(outBytes, data.out_name, 'application/octet-stream'); });
    out.innerHTML = '';
    out.appendChild(a);
    downloadBytes(outBytes, data.out_name, 'application/octet-stream');
  } catch (e) {
    logLineFml('ERROR: ' + e.message);
    out.textContent = 'Error: ' + e.message;
  } finally { btn.disabled = false; }
}

document.getElementById('fmlInspectBtn').addEventListener('click', inspectFml);
document.getElementById('fmlOptimizeBtn').addEventListener('click', optimizeFml);
document.getElementById('toFmpBtn').addEventListener('click', () => convertFml('fmp'));
document.getElementById('toFmlBtn').addEventListener('click', () => convertFml('fml'));

// route /fml
if (location.pathname.startsWith('/fml')) showView('fml');
