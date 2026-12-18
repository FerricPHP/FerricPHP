// Service Worker for buzz-rust-php.wasm client-side PHP apps (WordPress, MediaWiki, etc.).
// Intercepts requests under `<scope>/wasm-app/<app>/*` and forwards them to the
// controlling try.html page, which executes them inside php-worker.js (buzz-rust-php.wasm).

self.addEventListener('install', () => {
  self.skipWaiting();
});

self.addEventListener('activate', (event) => {
  event.waitUntil(self.clients.claim());
});

const SCOPE_PATH = new URL('./', self.registration.scope).pathname.replace(/\/$/, '');
const MOUNT_PREFIX = `${SCOPE_PATH}/wasm-app/`;

self.addEventListener('fetch', (event) => {
  const url = new URL(event.request.url);
  if (url.origin !== self.location.origin) return;
  if (!url.pathname.startsWith(MOUNT_PREFIX)) return;

  event.respondWith(handleWasmFetch(event));
});

async function findControllerClient(clientId) {
  const all = await self.clients.matchAll({ type: 'window', includeUncontrolled: true });
  // Prefer a try.html window (the iframe's parent page running the Web Worker).
  const tryWin = all.find((c) => c.url.includes('try.html'));
  if (tryWin) return tryWin;
  if (clientId) {
    const direct = await self.clients.get(clientId);
    if (direct) return direct;
  }
  return all[0] || null;
}

async function handleWasmFetch(event) {
  const client = await findControllerClient(event.clientId);
  if (!client) {
    return new Response(
      '<h1>WASM PHP runtime not attached</h1><p>Open <a href="../try.html">try.html</a> to launch the WASM PHP worker.</p>',
      { status: 503, headers: { 'Content-Type': 'text/html; charset=utf-8' } }
    );
  }

  const req = event.request;
  const url = new URL(req.url);
  const headers = [];
  for (const [k, v] of req.headers.entries()) {
    headers.push([k, v]);
  }
  let bodyBuf = new ArrayBuffer(0);
  if (req.method !== 'GET' && req.method !== 'HEAD') {
    bodyBuf = await req.arrayBuffer();
  }

  return new Promise((resolve) => {
    const ch = new MessageChannel();
    const timer = setTimeout(() => {
      resolve(new Response('WASM PHP request timed out (30s)', { status: 504 }));
    }, 30000);

    ch.port1.onmessage = (ev) => {
      clearTimeout(timer);
      const msg = ev.data || {};
      if (msg.error) {
        resolve(new Response(`WASM PHP error: ${msg.error}`, {
          status: 500,
          headers: { 'Content-Type': 'text/plain; charset=utf-8' },
        }));
        return;
      }
      const respHeaders = new Headers();
      for (const [k, v] of (msg.headers || [])) {
        // Avoid forbidden response headers in Fetch Response constructor.
        const lc = k.toLowerCase();
        if (lc === 'transfer-encoding' || lc === 'connection' || lc === 'content-length') continue;
        try {
          respHeaders.append(k, v);
        } catch (_) { /* ignore invalid header values */ }
      }
      if (!respHeaders.has('Content-Type')) {
        respHeaders.set('Content-Type', 'text/html; charset=utf-8');
      }
      const status = msg.status || 200;
      const body = (status === 204 || status === 304) ? null : new Uint8Array(msg.body || []);
      resolve(new Response(body, { status, headers: respHeaders }));
    };

    client.postMessage(
      {
        type: 'wasm-fetch',
        method: req.method,
        origin: url.origin,
        pathname: url.pathname,
        search: url.search,
        mountPrefix: MOUNT_PREFIX,
        headers,
        body: bodyBuf,
      },
      bodyBuf.byteLength ? [ch.port2, bodyBuf] : [ch.port2]
    );
  });
}
