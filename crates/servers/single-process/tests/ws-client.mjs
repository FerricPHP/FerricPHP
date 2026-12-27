// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//
// End-to-end checks of php-server's WebSockets with node's own client
// (node 22 or later), against the handler files smoke.sh writes:
//
//   node ws-client.mjs ws://127.0.0.1:PORT
const base = process.argv[2];
const http = base.replace(/^ws/, 'http');
let failed = 0;
const check = (name, ok, got) => {
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${name}${ok ? '' : ': ' + JSON.stringify(got)}`);
  if (!ok) failed++;
};
function open(path, protocols) {
  return new Promise((resolve, reject) => {
    const ws = new WebSocket(base + path, protocols);
    ws.binaryType = 'arraybuffer';
    const msgs = [], waiters = [];
    ws.onmessage = (e) => {
      const d = typeof e.data === 'string' ? e.data : Buffer.from(e.data).toString();
      waiters.length ? waiters.shift()(d) : msgs.push(d);
    };
    ws.next = (ms = 3000) => new Promise((r) => {
      if (msgs.length) return r(msgs.shift());
      const t = setTimeout(() => r('(timeout)'), ms);
      waiters.push((d) => { clearTimeout(t); r(d); });
    });
    ws.closedP = new Promise((r) => { ws.onclose = (e) => r({ code: e.code, reason: e.reason }); });
    ws.onopen = () => resolve(ws);
    ws.onerror = () => reject(new Error('failed'));
  });
}
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

const a = await open('/echo?name=ann', ['echo']);
check('subprotocol chosen by open()', a.protocol === 'echo', a.protocol);
a.send('hi');
let m = await a.next();
check('per-event echo, handshake $_GET and cwd', m === 'ann: hi [fpm-fcgi ws /echo.php -]', m);
a.send(new Uint8Array([104, 105]));
m = await a.next();
check('binary', m.startsWith('ann: hi (binary)'), m);
let t0 = performance.now();
for (let i = 0; i < 200; i++) { a.send('x' + i); await a.next(); }
console.log(`     (per-event round trip: ${((performance.now() - t0) / 200).toFixed(2)} ms)`);
a.send('bye');
let c = await a.closedP;
check('close from PHP', c.code === 4000 && c.reason === 'bye', c);

const r = await open('/rooms/blue/7');
r.send('?');
m = await r.next();
check('index.php with PATH_INFO', m === 'rooms /blue/7', m);
r.close(1000);

try { await open('/deny'); check('refused', false, 'opened'); } catch { check('refused', true); }
let res;
const ok = await open('/deny?token=ok');
check('accepted with token', ok.readyState === 1, ok.readyState);
ok.close();

const x = await open('/chat'), y = await open('/chat');
x.send('count');
m = await x.next();
check('persistent state kept', /^count=2 members=\d+,\d+$/.test(m), m);
x.send('hello');
m = await y.next();
check('room publish', / says hello$/.test(m), m);
res = await (await fetch(http + '/send.php?m=yo')).text();
check('a page publishes to the room', res === 'sent to 2\n', res);
check('first got it', (await x.next()) === 'from page: yo', '');
check('second got it', (await y.next()) === 'from page: yo', '');
x.send('throw');
await sleep(100);
x.send('count');
m = await x.next();
check('an exception ends only its event', /^count=2/.test(m), m);
x.send('exit');
await sleep(100);
x.send('count');
m = await x.next();
check('exit ends only its event', /^count=2/.test(m), m);
y.close(1000, 'done');
await y.closedP;
await sleep(200);
x.send('count');
m = await x.next();
check('close event ran', /^count=1 members=\d+$/.test(m), m);

const b = await open('/broken');
b.send('x');
await sleep(200);
check('a fatal error in a per-event handler leaves the connection open', b.readyState === 1, b.readyState);
b.close();

res = await fetch(http + '/ws/echo.php');
check('handler files are no pages', res.status === 404, res.status);
res = await fetch(http + '/ws-page.php');
check('pages still work', (await res.text()) === 'page\n', '');
try { await open('/nothing'); check('no handler: refused', false, 'opened'); } catch { check('no handler: refused', true); }
x.close();
console.log(failed ? `${failed} FAILED` : 'all passed');
process.exit(failed ? 1 : 0);
