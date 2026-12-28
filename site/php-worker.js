// Dedicated Web Worker hosting ferricphp.wasm + Emscripten MEMFS.
// Supports:
//   - init: loads wasm/ferricphp.js + .wasm and pre-warms the Rust PHP VM
//   - mount: lazily downloads & unpacks bundles/<app>.tar.gz into MEMFS (/www/<app>)
//   - eval: runs inline PHP snippets directly
//   - request: handles full HTTP requests forwarded from the Service Worker

let mod = null;
const mountedApps = new Set();
const cookieJar = new Map(); // app -> Map<name, value>

const MIME_TYPES = {
  html: 'text/html; charset=utf-8',
  htm: 'text/html; charset=utf-8',
  css: 'text/css; charset=utf-8',
  js: 'application/javascript; charset=utf-8',
  mjs: 'application/javascript; charset=utf-8',
  json: 'application/json; charset=utf-8',
  svg: 'image/svg+xml',
  png: 'image/png',
  jpg: 'image/jpeg',
  jpeg: 'image/jpeg',
  gif: 'image/gif',
  webp: 'image/webp',
  ico: 'image/x-icon',
  woff: 'font/woff',
  woff2: 'font/woff2',
  ttf: 'font/ttf',
  eot: 'application/vnd.ms-fontobject',
  xml: 'application/xml; charset=utf-8',
  txt: 'text/plain; charset=utf-8',
};

const enc = new TextEncoder();
const dec = new TextDecoder();

function postStatus(phase, detail) {
  self.postMessage({ type: 'status', phase, detail });
}

async function ensureWasm() {
  if (mod) return mod;
  postStatus('loading-wasm', 'Downloading & compiling ferricphp.wasm…');
  importScripts('./wasm/ferricphp.js');
  mod = await createFerricPhp({
    locateFile: (p) => `./wasm/${p}`,
    print: () => {},
    printErr: (txt) => self.postMessage({ type: 'log', text: `[wasm] ${txt}` }),
  });
  mod._php_wasm_init();
  try { mod.FS.mkdir('/www'); } catch (_) {}
  try { mod.FS.mkdir('/tmp'); } catch (_) {}
  postStatus('ready', 'ferricphp.wasm ready');
  return mod;
}

function mkdirp(FS, path) {
  const parts = path.split('/').filter(Boolean);
  let cur = '';
  for (const part of parts) {
    cur += '/' + part;
    try { FS.mkdir(cur); } catch (_) {}
  }
}

// Zero-dependency POSIX/USTAR tar extractor directly into Emscripten MEMFS.
function untarIntoMemfs(FS, tarBytes, destRoot) {
  let offset = 0;
  let files = 0;
  let longName = null;
  const len = tarBytes.length;

  while (offset + 512 <= len) {
    const hdr = tarBytes.subarray(offset, offset + 512);
    // Two zero blocks signal end of archive.
    let allZero = true;
    for (let i = 0; i < 512; i++) {
      if (hdr[i] !== 0) { allZero = false; break; }
    }
    if (allZero) break;

    let name = dec.decode(hdr.subarray(0, 100)).replace(/\0.*$/, '');
    const prefix = dec.decode(hdr.subarray(345, 500)).replace(/\0.*$/, '');
    if (prefix && !longName) name = `${prefix}/${name}`;
    if (longName) { name = longName; longName = null; }

    const sizeOct = dec.decode(hdr.subarray(124, 136)).replace(/\0.*$/, '').trim();
    const size = sizeOct ? parseInt(sizeOct, 8) : 0;
    const typeFlag = hdr[156];
    offset += 512;

    const data = tarBytes.subarray(offset, offset + size);
    const padded = Math.ceil(size / 512) * 512;
    offset += padded;

    // GNU LongLink ('L' = 76)
    if (typeFlag === 76) {
      longName = dec.decode(data).replace(/\0.*$/, '');
      continue;
    }
    // PAX extended header ('x' = 120, 'g' = 103)
    if (typeFlag === 120 || typeFlag === 103) {
      const text = dec.decode(data);
      const m = text.match(/\d+ path=([^\n]+)\n/);
      if (m) longName = m[1];
      continue;
    }

    const clean = name.replace(/^\.\/?/, '').replace(/^\/+/, '');
    if (!clean || clean.includes('..')) continue;
    const fullPath = `${destRoot}/${clean}`;

    if (typeFlag === 53 || clean.endsWith('/')) { // directory ('5')
      mkdirp(FS, fullPath.replace(/\/+$/, ''));
    } else if (typeFlag === 0 || typeFlag === 48) { // regular file ('\0' or '0')
      const slash = fullPath.lastIndexOf('/');
      if (slash > 0) mkdirp(FS, fullPath.slice(0, slash));
      FS.writeFile(fullPath, data);
      files++;
    }
  }
  return files;
}

async function mountApp(app) {
  await ensureWasm();
  if (mountedApps.has(app)) return;
  const url = `./bundles/${app}.tar.gz`;
  postStatus('loading-app', `Downloading ${app}.tar.gz…`);
  const resp = await fetch(url);
  if (!resp.ok) {
    throw new Error(`Failed to fetch ${url} (HTTP ${resp.status})`);
  }
  const totalBytes = Number(resp.headers.get('Content-Length') || 0);
  const gzBuf = await resp.arrayBuffer();
  const mb = ((totalBytes || gzBuf.byteLength) / (1024 * 1024)).toFixed(1);
  postStatus('unpacking-app', `Decompressing ${app} (${mb} MB) into WASM MEMFS…`);

  const ds = new DecompressionStream('gzip');
  const tarBuf = await new Response(new Blob([gzBuf]).stream().pipeThrough(ds)).arrayBuffer();
  const count = untarIntoMemfs(mod.FS, new Uint8Array(tarBuf), '/www');
  mountedApps.add(app);
  postStatus('ready', `${app} mounted (${count.toLocaleString()} files in MEMFS)`);
}

function readResponseEnvelope(ptr) {
  const view = new DataView(mod.HEAPU8.buffer, ptr);
  const totalLen = view.getUint32(0, true);
  const metaLen = view.getUint32(4, true);
  const metaBytes = mod.HEAPU8.slice(ptr + 8, ptr + 8 + metaLen);
  const bodyBytes = mod.HEAPU8.slice(ptr + 8 + metaLen, ptr + 4 + totalLen);
  mod._php_wasm_free_buf(ptr);
  const meta = JSON.parse(dec.decode(metaBytes));
  return { meta, bodyBytes };
}

function evalPhp(code) {
  const codeBytes = enc.encode(code);
  const ptr = mod._malloc(codeBytes.length || 1);
  if (codeBytes.length) mod.HEAPU8.set(codeBytes, ptr);
  const respPtr = mod._php_wasm_eval(ptr, codeBytes.length);
  mod._free(ptr);
  return readResponseEnvelope(respPtr);
}

function fsStat(path) {
  try {
    return mod.FS.stat(path);
  } catch (_) {
    return null;
  }
}

function isFile(path) {
  const st = fsStat(path);
  return st && mod.FS.isFile(st.mode);
}

function isDir(path) {
  const st = fsStat(path);
  return st && mod.FS.isDir(st.mode);
}

function extOf(path) {
  const slash = path.lastIndexOf('/');
  const dot = path.lastIndexOf('.');
  if (dot <= slash) return '';
  return path.slice(dot + 1).toLowerCase();
}

function applyCookies(app, headers) {
  const jar = cookieJar.get(app);
  if (!jar || jar.size === 0) return headers;
  const existing = headers.find(([k]) => k.toLowerCase() === 'cookie');
  const jarStr = Array.from(jar.entries()).map(([k, v]) => `${k}=${v}`).join('; ');
  if (existing) {
    existing[1] = `${existing[1]}; ${jarStr}`;
    return headers;
  }
  return [...headers, ['Cookie', jarStr]];
}

function storeSetCookies(app, respHeaders) {
  for (const [k, v] of respHeaders) {
    if (k.toLowerCase() !== 'set-cookie') continue;
    const first = v.split(';')[0];
    const eq = first.indexOf('=');
    if (eq <= 0) continue;
    if (!cookieJar.has(app)) cookieJar.set(app, new Map());
    cookieJar.get(app).set(first.slice(0, eq).trim(), first.slice(eq + 1).trim());
  }
}

function handleAppRequest(msg) {
  const mountPrefix = msg.mountPrefix; // e.g. "/FerricPHP/wasm-app/"
  const rel = msg.pathname.slice(mountPrefix.length); // e.g. "wordpress/wp-includes/..."
  const slash = rel.indexOf('/');
  const app = slash === -1 ? rel : rel.slice(0, slash);
  const subPath = slash === -1 ? '/' : rel.slice(slash) || '/';

  if (!mountedApps.has(app)) {
    return {
      status: 404,
      headers: [['Content-Type', 'text/plain; charset=utf-8']],
      body: enc.encode(`App '${app}' is not mounted yet.`),
      elapsed_ms: 0,
      stderr: '',
    };
  }

  const docroot = `/www/${app}`;
  const appBase = `${mountPrefix}${app}`; // e.g. "/wasm-app/wordpress"
  let decodedSub = subPath;
  try { decodedSub = decodeURIComponent(subPath); } catch (_) {}
  const fsCandidate = `${docroot}${decodedSub}`;

  // 1. Direct static asset (CSS, JS, images, fonts) served straight from MEMFS.
  if (isFile(fsCandidate) && extOf(fsCandidate) !== 'php') {
    const data = mod.FS.readFile(fsCandidate);
    const mime = MIME_TYPES[extOf(fsCandidate)] || 'application/octet-stream';
    return {
      status: 200,
      headers: [
        ['Content-Type', mime],
        ['Cache-Control', 'public, max-age=3600'],
      ],
      body: data,
      elapsed_ms: 0,
      stderr: '',
      isStatic: true,
    };
  }

  // 2. Resolve target PHP script (exact .php file, directory/index.php, or the index page index.php).
  let script = `${docroot}/index.php`;
  let scriptName = `${appBase}/index.php`;
  let pathInfo = '';

  if (isFile(fsCandidate) && extOf(fsCandidate) === 'php') {
    script = fsCandidate;
    scriptName = `${appBase}${decodedSub}`;
  } else if (isDir(fsCandidate) && isFile(`${fsCandidate.replace(/\/$/, '')}/index.php`)) {
    const cleanDir = decodedSub.replace(/\/$/, '');
    script = `${docroot}${cleanDir}/index.php`;
    scriptName = `${appBase}${cleanDir}/index.php`;
  } else if (decodedSub.includes('.php/')) {
    const idx = decodedSub.indexOf('.php/');
    const candidate = `${docroot}${decodedSub.slice(0, idx + 4)}`;
    if (isFile(candidate)) {
      script = candidate;
      scriptName = `${appBase}${decodedSub.slice(0, idx + 4)}`;
      pathInfo = decodedSub.slice(idx + 4);
    }
  }

  const originUrl = new URL(msg.origin);
  const query = (msg.search || '').replace(/^\?/, '');
  const reqHeaders = applyCookies(app, [
    ...(msg.headers || []),
    ['X-Wasm-Origin', msg.origin],
    ['X-Wasm-Base', appBase],
  ]);

  const reqObj = {
    method: msg.method || 'GET',
    uri: msg.pathname,
    query,
    docroot,
    script,
    script_name: scriptName,
    path_info: pathInfo,
    host: originUrl.host,
    port: originUrl.port ? Number(originUrl.port) : (originUrl.protocol === 'https:' ? 443 : 80),
    https: originUrl.protocol === 'https:',
    headers: reqHeaders,
  };

  const reqJsonBytes = enc.encode(JSON.stringify(reqObj));
  const bodyBytes = msg.body ? new Uint8Array(msg.body) : new Uint8Array(0);
  const reqPtr = mod._malloc(reqJsonBytes.length || 1);
  mod.HEAPU8.set(reqJsonBytes, reqPtr);
  const bodyPtr = bodyBytes.length ? mod._malloc(bodyBytes.length) : 0;
  if (bodyBytes.length) mod.HEAPU8.set(bodyBytes, bodyPtr);

  const respPtr = mod._php_wasm_request(reqPtr, reqJsonBytes.length, bodyPtr, bodyBytes.length);
  mod._free(reqPtr);
  if (bodyPtr) mod._free(bodyPtr);

  const { meta, bodyBytes: outBody } = readResponseEnvelope(respPtr);
  storeSetCookies(app, meta.headers || []);

  // Rewrite relative root Location redirects to stay under the mounted app prefix.
  const outHeaders = (meta.headers || []).map(([k, v]) => {
    if (k.toLowerCase() === 'location' && v.startsWith('/') && !v.startsWith(appBase)) {
      return [k, `${appBase}${v}`];
    }
    return [k, v];
  });

  return {
    status: meta.status,
    headers: outHeaders,
    body: outBody,
    elapsed_ms: meta.elapsed_ms,
    stderr: meta.stderr || '',
    php_version: meta.php_version,
  };
}

function execScript(msg) {
  const docroot = msg.docroot || '/www/demos';
  const script = msg.script;
  const reqObj = {
    method: msg.method || 'GET',
    uri: msg.uri || script,
    query: msg.query || '',
    docroot,
    script,
    script_name: msg.scriptName || script,
    path_info: msg.pathInfo || '',
    host: 'wasm.local',
    port: 443,
    https: true,
    headers: msg.headers || [],
  };

  const reqJsonBytes = enc.encode(JSON.stringify(reqObj));
  let bodyBytes;
  if (typeof msg.body === 'string') {
    bodyBytes = enc.encode(msg.body);
  } else if (msg.body instanceof ArrayBuffer) {
    bodyBytes = new Uint8Array(msg.body);
  } else if (ArrayBuffer.isView(msg.body)) {
    bodyBytes = new Uint8Array(msg.body.buffer, msg.body.byteOffset, msg.body.byteLength);
  } else {
    bodyBytes = new Uint8Array(0);
  }

  const reqPtr = mod._malloc(reqJsonBytes.length || 1);
  mod.HEAPU8.set(reqJsonBytes, reqPtr);
  const bodyPtr = bodyBytes.length ? mod._malloc(bodyBytes.length) : 0;
  if (bodyBytes.length) mod.HEAPU8.set(bodyBytes, bodyPtr);

  const respPtr = mod._php_wasm_request(reqPtr, reqJsonBytes.length, bodyPtr, bodyBytes.length);
  mod._free(reqPtr);
  if (bodyPtr) mod._free(bodyPtr);

  const { meta, bodyBytes: outBody } = readResponseEnvelope(respPtr);
  return {
    status: meta.status,
    headers: meta.headers || [],
    body: outBody,
    elapsed_ms: meta.elapsed_ms,
    stderr: meta.stderr || '',
    php_version: meta.php_version,
  };
}

self.onmessage = async (ev) => {
  const msg = ev.data || {};
  const id = msg.id;
  try {
    if (msg.type === 'init') {
      await ensureWasm();
      self.postMessage({ id, ok: true });
    } else if (msg.type === 'mount') {
      await mountApp(msg.app);
      self.postMessage({ id, ok: true, app: msg.app });
    } else if (msg.type === 'mountFiles') {
      await ensureWasm();
      const files = msg.files || {};
      let count = 0;
      for (const [path, content] of Object.entries(files)) {
        const slash = path.lastIndexOf('/');
        if (slash > 0) mkdirp(mod.FS, path.slice(0, slash));
        const bytes = typeof content === 'string' ? enc.encode(content) : new Uint8Array(content);
        mod.FS.writeFile(path, bytes);
        count++;
      }
      self.postMessage({ id, ok: true, count });
    } else if (msg.type === 'deleteFile') {
      await ensureWasm();
      for (const p of (msg.paths || [msg.path]).filter(Boolean)) {
        try { mod.FS.unlink(p); } catch (_) {}
      }
      self.postMessage({ id, ok: true });
    } else if (msg.type === 'execScript') {
      await ensureWasm();
      const res = execScript(msg);
      const buf = res.body.buffer.slice(res.body.byteOffset, res.body.byteOffset + res.body.byteLength);
      self.postMessage(
        {
          id,
          ok: true,
          status: res.status,
          headers: res.headers,
          body: buf,
          elapsed_ms: res.elapsed_ms,
          stderr: res.stderr,
          php_version: res.php_version,
        },
        [buf]
      );
    } else if (msg.type === 'eval') {
      await ensureWasm();
      const { meta, bodyBytes } = evalPhp(msg.code || '');
      self.postMessage(
        { id, ok: true, meta, body: bodyBytes.buffer },
        [bodyBytes.buffer]
      );
    } else if (msg.type === 'request') {
      await ensureWasm();
      const res = handleAppRequest(msg.req);
      const buf = res.body.buffer.slice(res.body.byteOffset, res.body.byteOffset + res.body.byteLength);
      self.postMessage(
        {
          id,
          ok: true,
          status: res.status,
          headers: res.headers,
          body: buf,
          elapsed_ms: res.elapsed_ms,
          stderr: res.stderr,
          isStatic: !!res.isStatic,
        },
        [buf]
      );
    }
  } catch (err) {
    self.postMessage({ id, ok: false, error: String(err && err.stack ? err.stack : err) });
  }
};
