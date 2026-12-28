#!/usr/bin/env node
// End-to-end Node.js smoke test for ferricphp.wasm:
//   1. Evaluates PHP (version, SQLite3/PDO, PCRE2, HTML5 DOM)
//   2. Unpacks site/bundles/wordpress.tar.gz into MEMFS and renders /
//   3. Unpacks site/bundles/mediawiki.tar.gz into MEMFS and renders Main_Page
import fs from 'node:fs';
import path from 'node:path';
import zlib from 'node:zlib';
import { createRequire } from 'node:module';

const require = createRequire(import.meta.url);
const root = path.resolve(path.dirname(new URL(import.meta.url).pathname), '..');
const wasmJs = path.join(root, 'site', 'wasm', 'ferricphp.js');
const wpBundle = path.join(root, 'site', 'bundles', 'wordpress.tar.gz');
const mwBundle = path.join(root, 'site', 'bundles', 'mediawiki.tar.gz');

const createFerricPhp = require(wasmJs);
const enc = new TextEncoder();
const dec = new TextDecoder();

function readEnvelope(mod, ptr) {
  const view = new DataView(mod.HEAPU8.buffer, ptr);
  const totalLen = view.getUint32(0, true);
  const metaLen = view.getUint32(4, true);
  const metaBytes = mod.HEAPU8.slice(ptr + 8, ptr + 8 + metaLen);
  const bodyBytes = mod.HEAPU8.slice(ptr + 8 + metaLen, ptr + 4 + totalLen);
  mod._php_wasm_free_buf(ptr);
  return { meta: JSON.parse(dec.decode(metaBytes)), body: dec.decode(bodyBytes) };
}

function evalPhp(mod, code) {
  const bytes = enc.encode(code);
  const ptr = mod._malloc(bytes.length || 1);
  if (bytes.length) mod.HEAPU8.set(bytes, ptr);
  const rptr = mod._php_wasm_eval(ptr, bytes.length);
  mod._free(ptr);
  return readEnvelope(mod, rptr);
}

function runReq(mod, reqObj) {
  const rbytes = enc.encode(JSON.stringify(reqObj));
  const ptr = mod._malloc(rbytes.length || 1);
  mod.HEAPU8.set(rbytes, ptr);
  const rptr = mod._php_wasm_request(ptr, rbytes.length, 0, 0);
  mod._free(ptr);
  return readEnvelope(mod, rptr);
}

function mkdirp(FS, p) {
  let cur = '';
  for (const seg of p.split('/').filter(Boolean)) {
    cur += '/' + seg;
    try { FS.mkdir(cur); } catch (_) {}
  }
}

function untarGz(FS, gzPath, destRoot) {
  const tar = zlib.gunzipSync(fs.readFileSync(gzPath));
  let off = 0, files = 0, longName = null;
  while (off + 512 <= tar.length) {
    const hdr = tar.subarray(off, off + 512);
    if (hdr.every((b) => b === 0)) break;
    let name = dec.decode(hdr.subarray(0, 100)).replace(/\0.*$/, '');
    const prefix = dec.decode(hdr.subarray(345, 500)).replace(/\0.*$/, '');
    if (prefix && !longName) name = `${prefix}/${name}`;
    if (longName) { name = longName; longName = null; }
    const sizeOct = dec.decode(hdr.subarray(124, 136)).replace(/\0.*$/, '').trim();
    const size = sizeOct ? parseInt(sizeOct, 8) : 0;
    const typeFlag = hdr[156];
    off += 512;
    const data = tar.subarray(off, off + size);
    off += Math.ceil(size / 512) * 512;
    if (typeFlag === 76) { longName = dec.decode(data).replace(/\0.*$/, ''); continue; }
    if (typeFlag === 120 || typeFlag === 103) {
      const m = dec.decode(data).match(/\d+ path=([^\n]+)\n/);
      if (m) longName = m[1];
      continue;
    }
    const clean = name.replace(/^\.\/?/, '').replace(/^\/+/, '');
    if (!clean || clean.includes('..')) continue;
    const full = `${destRoot}/${clean}`;
    if (typeFlag === 53 || clean.endsWith('/')) {
      mkdirp(FS, full.replace(/\/+$/, ''));
    } else if (typeFlag === 0 || typeFlag === 48) {
      const s = full.lastIndexOf('/');
      if (s > 0) mkdirp(FS, full.slice(0, s));
      FS.writeFile(full, data);
      files++;
    }
  }
  return files;
}

const mod = await createFerricPhp({ print: () => {}, printErr: (s) => console.error('[wasm]', s) });
mod._php_wasm_init();
mkdirp(mod.FS, '/www');
mkdirp(mod.FS, '/tmp');

// 1. Core PHP + SQLite3 + PCRE2 + HTML5 DOM test
const ev = evalPhp(mod, `<?php
$pdo = new PDO('sqlite::memory:');
$pdo->exec('CREATE TABLE t (x INT); INSERT INTO t VALUES (42);');
$v = $pdo->query('SELECT x FROM t')->fetchColumn();
$re = preg_replace('/(\\d+)/', '[$1]', "val=$v");
$doc = Dom\\HTMLDocument::createFromString('<!doctype html><p class="hi">ok</p>');
echo PHP_VERSION . '|' . $re . '|' . $doc->querySelector('p.hi')->textContent;
`);
console.log('eval:', ev.meta.status, ev.meta.elapsed_ms + 'ms', 'body=', ev.body);
if (ev.meta.status !== 200 || !ev.body.includes('val=[42]|ok')) {
  throw new Error('Core eval smoke test failed: ' + JSON.stringify(ev));
}

// 1b. `===` on objects and resources compares the pointer, which is only the
// low half of the 8-byte value word on wasm32; values array_pop/array_shift
// return leave the high half as it was (RemexHtml's tree builder, and so
// MediaWiki, depend on this). Expected output from C PHP.
const ident = evalPhp(mod, `<?php
$o = new stdClass; $p = new stdClass; $f = fopen('php://memory', 'r');
$a = [$p, $o, $f]; $b = [$o, $f];
$s = [$p, $o];
for ($i = 0; $i < 3 && ($n = array_pop($s)) !== $p; $i++);
echo (int)(array_pop($a) === $f), (int)(array_pop($a) !== $o),
     (int)(array_shift($b) === $o), (int)(array_shift($b) === $f),
     (int)($n === $p), (int)in_array($o, [$p, $o], true);
`);
console.log('identity:', ident.meta.status, 'body=', ident.body);
if (ident.meta.status !== 200 || ident.body !== '101111') {
  throw new Error('Identity smoke test failed: ' + JSON.stringify(ident));
}

// 1c. VACUUM of SQLite files in MEMFS, with one connection and beside another.
// Expected output from C PHP.
const gap = path.join(root, 'crates', 'php-sqlite', 'tests', 'gaps', 'vacuum_connections');
const vacuum = evalPhp(mod, fs.readFileSync(gap + '.php', 'utf8'));
const vacuumOk = vacuum.body === fs.readFileSync(gap + '.out', 'utf8');
console.log('vacuum:', vacuum.meta.status, vacuum.meta.elapsed_ms + 'ms', vacuumOk ? 'as C' : 'not as C');
if (vacuum.meta.status !== 200 || !vacuumOk) {
  throw new Error('SQLite VACUUM smoke test failed: ' + vacuum.body);
}

// 2. WordPress in WASM MEMFS
if (fs.existsSync(wpBundle)) {
  const n = untarGz(mod.FS, wpBundle, '/www');
  console.log(`Mounted WordPress (${n} files)`);
  const wp = runReq(mod, {
    method: 'GET',
    uri: '/wasm-app/wordpress/',
    query: '',
    docroot: '/www/wordpress',
    script: '/www/wordpress/index.php',
    script_name: '/wasm-app/wordpress/index.php',
    host: 'wasm.local',
    port: 443,
    https: true,
    headers: [
      ['X-Wasm-Origin', 'https://wasm.local'],
      ['X-Wasm-Base', '/wasm-app/wordpress'],
    ],
  });
  console.log('WordPress WASM:', wp.meta.status, wp.meta.elapsed_ms + 'ms', wp.body.length + ' bytes');
  if (wp.meta.status !== 200 || !wp.body.includes('Hello from FerricPHP')) {
    console.error('WP stderr:', wp.meta.stderr);
    console.error('WP body head:', wp.body.slice(0, 600));
    throw new Error('WordPress WASM render failed');
  }
}

// 3. MediaWiki in WASM MEMFS
if (fs.existsSync(mwBundle)) {
  const n = untarGz(mod.FS, mwBundle, '/www');
  console.log(`Mounted MediaWiki (${n} files)`);
  const mw = runReq(mod, {
    method: 'GET',
    uri: '/wasm-app/mediawiki/index.php',
    query: 'title=Main_Page',
    docroot: '/www/mediawiki',
    script: '/www/mediawiki/index.php',
    script_name: '/wasm-app/mediawiki/index.php',
    host: 'wasm.local',
    port: 443,
    https: true,
    headers: [
      ['X-Wasm-Origin', 'https://wasm.local'],
      ['X-Wasm-Base', '/wasm-app/mediawiki'],
    ],
  });
  console.log('MediaWiki WASM:', mw.meta.status, mw.meta.elapsed_ms + 'ms', mw.body.length + ' bytes');
  if (mw.meta.status !== 200 || !mw.body.includes('Welcome to FerricPHP')) {
    console.error('MW stderr:', mw.meta.stderr);
    console.error('MW body head:', mw.body.slice(0, 600));
    throw new Error('MediaWiki WASM render failed');
  }
}

// 4. Interactive WASM demos (3D WebGL, Space Invaders, Rusty Jump Platformer, php-server WebSockets)
const demosDir = path.join(root, 'site', 'demos');
if (fs.existsSync(demosDir)) {
  mkdirp(mod.FS, '/www/demos');
  for (const name of ['webgl3d', 'invaders', 'platformer', 'ws_sandbox']) {
    const src = path.join(demosDir, `${name}-php.txt`);
    if (fs.existsSync(src)) {
      mod.FS.writeFile(`/www/demos/${name}.php`, fs.readFileSync(src));
    }
  }
  const runDemo = (script, query = '', method = 'GET', bodyStr = '') => {
    const rbytes = enc.encode(JSON.stringify({
      method,
      uri: script,
      query,
      docroot: '/www/demos',
      script,
      script_name: script,
      host: 'wasm.local',
      port: 443,
      https: true,
      headers: [],
    }));
    const bbytes = bodyStr ? enc.encode(bodyStr) : new Uint8Array(0);
    const rp = mod._malloc(rbytes.length);
    mod.HEAPU8.set(rbytes, rp);
    const bp = bbytes.length ? mod._malloc(bbytes.length) : 0;
    if (bbytes.length) mod.HEAPU8.set(bbytes, bp);
    const ptr = mod._php_wasm_request(rp, rbytes.length, bp, bbytes.length);
    mod._free(rp);
    if (bp) mod._free(bp);
    const dv = new DataView(mod.HEAPU8.buffer, ptr);
    const tot = dv.getUint32(0, true);
    const ml = dv.getUint32(4, true);
    const meta = JSON.parse(dec.decode(mod.HEAPU8.slice(ptr + 8, ptr + 8 + ml)));
    const rawBody = mod.HEAPU8.slice(ptr + 8 + ml, ptr + 4 + tot);
    mod._php_wasm_free_buf(ptr);
    if (meta.status !== 200 || meta.stderr) {
      throw new Error(`Demo ${script}?${query} failed: status=${meta.status} stderr=${meta.stderr}`);
    }
    return { meta, rawBody };
  };

  for (const sc of ['torus', 'ocean', 'galaxy', 'dna']) {
    const { rawBody } = runDemo('/www/demos/webgl3d.php', `scene=${sc}&t=0.5&dt=0.016&detail=2&reset=1`);
    const dv = new DataView(rawBody.buffer, rawBody.byteOffset, rawBody.byteLength);
    if (dv.getUint32(0, true) !== 0x33445048) throw new Error(`webgl3d.php bad magic for ${sc}`);
  }
  const inv = JSON.parse(dec.decode(runDemo('/www/demos/invaders.php', 'action=tick&dt=0.016&r=1&f=1&reset=1').rawBody));
  if (!inv.aliens || inv.aliens.length !== 55 || inv.pBullets.length !== 1) {
    throw new Error('invaders.php smoke test failed');
  }
  const plat = JSON.parse(dec.decode(runDemo('/www/demos/platformer.php', 'action=tick&dt=0.016&r=1&j=1&reset=1').rawBody));
  if (!plat.solids || plat.level !== 1) {
    throw new Error('platformer.php smoke test failed');
  }
  runDemo('/www/demos/ws_sandbox.php', '', 'POST', JSON.stringify({ handler: 'chat', event: 'reset' }));
  runDemo('/www/demos/ws_sandbox.php', '', 'POST', JSON.stringify({ handler: 'chat', event: 'open', id: 1, name: 'Alice', room: 'lobby' }));
  const wsAnn = JSON.parse(dec.decode(runDemo('/www/demos/ws_sandbox.php', '', 'POST', JSON.stringify({ handler: 'chat', event: 'announce', data: 'hi' })).rawBody));
  if (wsAnn.delivered !== 1) throw new Error('ws_sandbox.php announce test failed');
  console.log('Interactive WASM demos (3D WebGL, Invaders, Platformer, WS Sandbox): OK');
}

console.log('ALL WASM SMOKE TESTS PASSED!');
