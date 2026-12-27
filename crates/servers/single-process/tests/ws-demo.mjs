// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//
// Checks of the WebSocket demo (site_demo_ws at the top of the repository)
// with node's own client (node 22 or later), against a php-server serving
// it, speaking to its handlers as its pages do:
//
//   php-server -t site_demo_ws -l 127.0.0.1:PORT &
//   node ws-demo.mjs ws://127.0.0.1:PORT
const base = process.argv[2];
const http = base.replace(/^ws/, 'http');
let failed = 0;
const check = (name, ok, got) => {
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${name}${ok ? '' : ': ' + JSON.stringify(got)}`);
  if (!ok) failed++;
};

// Opens a connection; `next()` takes its next message, `until(type, text)`
// the next one of a type (and text, when given), dropping those before it.
function open(path) {
  return new Promise((resolve, reject) => {
    const ws = new WebSocket(base + path);
    ws.binaryType = 'arraybuffer';
    const msgs = [], waiters = [];
    ws.onmessage = (e) => {
      const d = typeof e.data === 'string' ? e.data : new Uint8Array(e.data);
      waiters.length ? waiters.shift()(d) : msgs.push(d);
    };
    ws.next = (ms = 3000) => new Promise((r) => {
      if (msgs.length) return r(msgs.shift());
      const t = setTimeout(() => r('(timeout)'), ms);
      waiters.push((d) => { clearTimeout(t); r(d); });
    });
    ws.until = async (type, text) => {
      for (;;) {
        const d = await ws.next();
        if (d === '(timeout)') return { type: '(timeout)' };
        const m = JSON.parse(d);
        if (m.type === type && (text === undefined || m.text === text)) return m;
      }
    };
    ws.closedP = new Promise((r) => { ws.onclose = (e) => r({ code: e.code, reason: e.reason }); });
    ws.onopen = () => resolve(ws);
    ws.onerror = () => reject(new Error('failed'));
  });
}
const say = (ws, text) => ws.send(JSON.stringify({ type: 'say', text }));

// The chat (ws/chat.php, persistent).
const refused = await open('/chat?room=lobby').then(() => false, () => true);
check('chat: no name: refused', refused, refused);

const ann = await open('/chat?name=Ann&room=lobby');
let w = await ann.until('welcome');
check('chat: welcome', w.name === 'Ann' && w.room === 'lobby' && w.history.length === 0
  && JSON.stringify(w.users) === '["Ann"]', w);
let m = await ann.until('system');
check('chat: one sees one\'s own arrival', m.text === 'Ann joined', m);

const bob = await open('/chat?name=Bob&room=lobby');
w = await bob.until('welcome');
check('chat: the history so far', w.history.length === 1 && w.history[0].text === 'Ann joined', w.history);
check('chat: who is in the room', JSON.stringify(w.users) === '["Ann","Bob"]', w.users);
m = await ann.until('system');
check('chat: an arrival is told', m.text === 'Bob joined', m);
m = await ann.until('users');
check('chat: the room\'s users follow', JSON.stringify(m.users) === '["Ann","Bob"]', m);

say(ann, '  hello, wörld <b>  ');
m = await bob.until('message');
check('chat: a message reaches the room', m.name === 'Ann' && m.text === 'hello, wörld <b>'
  && Number.isInteger(m.time), m);
m = await ann.until('message');
check('chat: and its sender', m.text === 'hello, wörld <b>', m);
ann.send('not json');
bob.send(new Uint8Array([1, 2, 3]));
say(bob, 'x'.repeat(600));
m = await ann.until('message');
check('chat: junk is ignored; a long message is cut to 500', m.name === 'Bob' && m.text.length === 500, m.text.length);

const cat = await open('/chat?name=Cat&room=dev');
w = await cat.until('welcome');
check('chat: another room starts empty', w.room === 'dev' && w.history.length === 0
  && JSON.stringify(w.users) === '["Cat"]', w);

bob.send(JSON.stringify({ type: 'join', room: 'dev' }));
w = await bob.until('welcome');
check('chat: a move to another room', w.room === 'dev' && JSON.stringify(w.users) === '["Bob","Cat"]', w);
m = await ann.until('system');
check('chat: the room left is told', m.text === 'Bob left', m);
m = await ann.until('users');
check('chat: and its users follow', JSON.stringify(m.users) === '["Ann"]', m);
m = await cat.until('system', 'Bob joined');
check('chat: the room entered is told', m.text === 'Bob joined', m);
bob.send(JSON.stringify({ type: 'join', room: 'Bad Room!' }));

const dan = await open('/chat?name=Dan&room=lobby');
w = await dan.until('welcome');
check('chat: a later arrival gets the messages so far',
  w.history.map((h) => h.text ?? '').join('|').startsWith('Ann joined|Bob joined|hello, wörld <b>|'), w.history);

// An ordinary page sends to every chat (announce.php).
let r = await fetch(`${http}/announce.php`, { method: 'POST', body: new URLSearchParams({ text: 'tea is ready' }) });
let t = await r.text();
check('announce: a page publishes to every chat connection', r.status === 200 && t === 'sent to 4 connections\n', t);
const got = await Promise.all([ann, bob, cat, dan].map((c) => c.until('announce')));
check('announce: each room has it', got.every((a) => a.text === 'tea is ready'), got);
r = await fetch(`${http}/announce.php`, { method: 'POST', body: new URLSearchParams({ text: ' ' }) });
check('announce: nothing to send: 400', r.status === 400, r.status);
r = await fetch(`${http}/announce.php`, { method: 'POST', headers: { Accept: 'text/html' },
  body: new URLSearchParams({ text: 'from a form' }) });
t = await r.text();
check('announce: a form gets the page', t.includes('Sent to 4 connections.'), t.slice(0, 200));
t = await (await fetch(`${http}/`)).text();
check('index: the open connections', t.includes('4 connections open now.'), t.slice(0, 300));

cat.close(1000, 'gone');
m = await bob.until('system');
check('chat: a departure is told', m.text === 'Cat left', m);
m = await bob.until('users');
check('chat: and the users follow', JSON.stringify(m.users) === '["Bob"]', m);
for (const c of [ann, bob, dan]) c.close();
await Promise.all([ann, bob, dan].map((c) => c.closedP));

// The echo (ws/echo.php, per event).
const e = await open('/echo');
m = await e.next();
check('echo: the greeting', /^Connected as #\d+\. Send anything/.test(m), m);
e.send('one');
m = await e.next();
check('echo: a message back', m === 'echo #1: one (static $calls: 1)', m);
e.send('two');
m = await e.next();
check('echo: the count is kept, the static is not', m === 'echo #2: two (static $calls: 1)', m);
const bytes = new Uint8Array([0, 255, 7, 128]);
e.send(bytes);
m = await e.next();
check('echo: binary comes back as binary', m instanceof Uint8Array && m.join() === bytes.join(), m);
e.send('bye');
const closed = await e.closedP;
check('echo: bye closes from the server', closed.code === 1000 && closed.reason === 'bye from the server', closed);

process.exit(failed ? 1 : 0);
