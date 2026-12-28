// Interactive php-server WebSocket Sandbox driver (site/demos/ws_sandbox.php).
// Demonstrates BOTH Persistent ('persistent' => true, ws/chat.php + announce.php)
// and Per-Event (clean VM per event, ws/echo.php) handlers running in ferricphp.wasm!

const CODE_SNIPPETS = {
  chat: `<?php
// site_demo_ws/ws/chat.php — Persistent WebSocket handler in php-server
// State ($users, $history) stays alive in PHP memory across connections!
$users = [];
$history = [];

return [
    'persistent' => true,

    'open' => static function (int $id) use (&$users, &$history): bool {
        $name = trim($_GET['name'] ?? 'Guest');
        $room = $_GET['room'] ?? 'lobby';
        $users[$id] = ['name' => $name, 'room' => $room];
        php_server_ws_join($id, 'all');
        php_server_ws_join($id, "chat:$room");
        php_server_ws_publish("chat:$room", json_encode([
            'type' => 'system', 'text' => "$name joined #$room"
        ]));
        return true;
    },

    'message' => static function (int $id, string $data, bool $binary) use (&$users, &$history): void {
        $msg = json_decode($data, true);
        if (($msg['type'] ?? '') === 'say') {
            $room = $users[$id]['room'];
            php_server_ws_publish("chat:$room", json_encode([
                'type' => 'message', 'name' => $users[$id]['name'], 'text' => $msg['text']
            ]));
        }
    },

    'close' => static function (int $id) use (&$users): void {
        unset($users[$id]);
    },
];`,
  echo: `<?php
// site_demo_ws/ws/echo.php — Per-Event WebSocket handler (clean VM per event!)
// Leave out 'persistent' => true and every message runs in a fresh isolated VM
// (zero memory leak risk!), using php_server_ws_set/get for connection KV state.
return [
    'open' => function (int $id): bool {
        php_server_ws_set($id, 'count', '0');
        php_server_ws_send($id, "Connected as #$id. Send anything; send 'bye' to close.");
        return true;
    },

    'message' => function (int $id, string $data, bool $binary): void {
        static $calls = 0; // Fresh VM every event: ALWAYS 1!
        $calls++;
        $count = (int) php_server_ws_get($id, 'count') + 1;
        php_server_ws_set($id, 'count', (string) $count);

        if ($data === 'bye') {
            php_server_ws_close($id, 1000, 'bye from the server');
        } else {
            php_server_ws_send($id, "echo #$count: $data (static \\$calls = $calls)");
        }
    },
];`,
  announce: `<?php
// site_demo_ws/announce.php — Ordinary HTTP page pushing to live WebSockets!
// Any standard PHP page in php-server can publish directly into WebSocket rooms.
$text = trim($_POST['text'] ?? '');
$sent = php_server_ws_publish('all', json_encode([
    'type' => 'announce',
    'text' => $text,
    'time' => time(),
]));
echo "Broadcast delivered to $sent live WebSocket clients!";`,
};

export function createWsSandboxDemo(host) {
  const scriptPath = '/www/demos/ws_sandbox.php';
  const wireLog = document.getElementById('ws-wire-log');
  const phpMsEl = document.getElementById('ws-php-ms');
  const codeView = document.getElementById('ws-code-preview');

  // Client 1 (Alice) & Client 2 (Bob)
  const clients = {
    1: {
      id: 1,
      name: 'Alice',
      room: 'lobby',
      open: false,
      logEl: document.getElementById('ws-c1-log'),
      usersEl: document.getElementById('ws-c1-users'),
      inputEl: document.getElementById('ws-c1-input'),
      roomSel: document.getElementById('ws-c1-room'),
      statusEl: document.getElementById('ws-c1-status'),
    },
    2: {
      id: 2,
      name: 'Bob',
      room: 'lobby',
      open: false,
      logEl: document.getElementById('ws-c2-log'),
      usersEl: document.getElementById('ws-c2-users'),
      inputEl: document.getElementById('ws-c2-input'),
      roomSel: document.getElementById('ws-c2-room'),
      statusEl: document.getElementById('ws-c2-status'),
    },
  };

  // Per-event Echo client (#3)
  const echoLog = document.getElementById('ws-echo-log');
  const echoInput = document.getElementById('ws-echo-input');
  const echoStatus = document.getElementById('ws-echo-status');
  let echoOpen = false;

  const announceInput = document.getElementById('ws-announce-input');

  // Cross-tab BroadcastChannel sync so opening two browser tabs also mirrors messages!
  let bc = null;
  try {
    if (typeof BroadcastChannel !== 'undefined') {
      bc = new BroadcastChannel('ferricphp-ws-sandbox');
      bc.onmessage = (ev) => {
        const m = ev.data || {};
        if (m.type === 'external-announce' && m.text) {
          dispatchWs({ handler: 'chat', event: 'announce', data: m.text }, true);
        }
      };
    }
  } catch (_) {}

  function esc(s) {
    return String(s).replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;');
  }

  function appendWire(line) {
    if (!wireLog) return;
    const ts = new Date().toTimeString().slice(0, 8);
    wireLog.textContent += `[${ts}] ${line}\n`;
    wireLog.scrollTop = wireLog.scrollHeight;
  }

  function appendChatLine(c, html, cls = '') {
    if (!c.logEl) return;
    const div = document.createElement('div');
    div.className = `ws-msg ${cls}`;
    div.innerHTML = html;
    c.logEl.appendChild(div);
    c.logEl.scrollTop = c.logEl.scrollHeight;
  }

  function appendEchoLine(text, cls = '') {
    if (!echoLog) return;
    const div = document.createElement('div');
    div.className = `ws-msg ${cls}`;
    div.textContent = text;
    echoLog.appendChild(div);
    echoLog.scrollTop = echoLog.scrollHeight;
  }

  function deliverOutbox(outbox) {
    for (const pkt of (outbox || [])) {
      const id = pkt.to;
      if (id === 3) {
        if (pkt.data) appendEchoLine(`← ${pkt.data}`, 'ws-msg-in');
        if (pkt.close) {
          echoOpen = false;
          if (echoStatus) {
            echoStatus.textContent = `Closed (${pkt.close[0]}: ${pkt.close[1]})`;
            echoStatus.className = 'pill pill-rust';
          }
          appendEchoLine(`⚡ Server closed socket: code ${pkt.close[0]} (${pkt.close[1]})`, 'ws-msg-sys');
        }
        continue;
      }
      const c = clients[id];
      if (!c) continue;
      try {
        const msg = JSON.parse(pkt.data);
        if (msg.type === 'welcome') {
          c.room = msg.room;
          if (c.roomSel) c.roomSel.value = msg.room;
          if (c.usersEl) c.usersEl.textContent = `In #${msg.room}: ${(msg.users || []).join(', ')}`;
          if (msg.history && msg.history.length) {
            appendChatLine(c, `<em>— replayed ${msg.history.length} recent messages from PHP memory —</em>`, 'ws-msg-sys');
            for (const h of msg.history.slice(-4)) {
              if (h.type === 'message') {
                appendChatLine(c, `<strong>${esc(h.name)}:</strong> ${esc(h.text)}`, 'ws-msg-hist');
              }
            }
          }
        } else if (msg.type === 'users') {
          if (c.usersEl) c.usersEl.textContent = `In #${c.room}: ${(msg.users || []).join(', ')}`;
        } else if (msg.type === 'system') {
          appendChatLine(c, `• ${esc(msg.text)}`, 'ws-msg-sys');
        } else if (msg.type === 'message') {
          const mine = msg.name === c.name;
          appendChatLine(c, `<strong>${esc(msg.name)}:</strong> ${esc(msg.text)}`, mine ? 'ws-msg-me' : 'ws-msg-in');
        } else if (msg.type === 'announce') {
          appendChatLine(c, `📢 <strong>[HTTP announce.php]</strong> ${esc(msg.text)}`, 'ws-msg-ann');
        }
      } catch (_) {
        appendChatLine(c, esc(pkt.data));
      }
    }
  }

  async function dispatchWs(bodyObj, fromBroadcast = false) {
    const res = await host.execScript(scriptPath, '', 'POST', JSON.stringify(bodyObj));
    if (phpMsEl) phpMsEl.textContent = `${res.elapsed_ms.toFixed(2)} ms`;
    const data = JSON.parse(new TextDecoder().decode(new Uint8Array(res.body)));
    appendWire(
      `${bodyObj.handler}.${bodyObj.event}(#${bodyObj.id ?? 'http'}) -> ${data.outbox ? data.outbox.length : 0} frames (${res.elapsed_ms.toFixed(2)} ms, ${data.mode || ''})`
    );
    deliverOutbox(data.outbox);
    if (!fromBroadcast && bc && bodyObj.event === 'announce') {
      bc.postMessage({ type: 'external-announce', text: bodyObj.data });
    }
    return data;
  }

  async function bootInitialConnections() {
    if (wireLog) wireLog.textContent = '';
    for (const c of Object.values(clients)) {
      if (c.logEl) c.logEl.innerHTML = '';
    }
    if (echoLog) echoLog.innerHTML = '';

    await dispatchWs({ handler: 'chat', event: 'reset' });

    // Open Alice & Bob into #lobby
    for (const c of Object.values(clients)) {
      c.room = 'lobby';
      c.open = true;
      if (c.statusEl) {
        c.statusEl.textContent = 'Connected';
        c.statusEl.className = 'pill pill-green';
      }
      await dispatchWs({ handler: 'chat', event: 'open', id: c.id, name: c.name, room: c.room });
    }

    // Open Per-Event Echo client (#3)
    echoOpen = true;
    if (echoStatus) {
      echoStatus.textContent = 'Connected #3';
      echoStatus.className = 'pill pill-blue';
    }
    await dispatchWs({ handler: 'echo', event: 'open', id: 3 });

    // Seed one friendly message from Alice so the chat looks alive immediately
    await dispatchWs({
      handler: 'chat',
      event: 'message',
      id: 1,
      data: JSON.stringify({ type: 'say', text: 'Hey Bob! Both sockets are talking through real PHP 8.5 in WASM!' }),
    });
  }

  // Wire chat client UIs
  for (const c of Object.values(clients)) {
    const sendBtn = document.getElementById(`ws-c${c.id}-send`);
    const doSend = async () => {
      if (!c.inputEl) return;
      const text = c.inputEl.value.trim();
      if (!text) return;
      c.inputEl.value = '';
      await dispatchWs({
        handler: 'chat',
        event: 'message',
        id: c.id,
        data: JSON.stringify({ type: 'say', text }),
      });
    };
    if (sendBtn) sendBtn.addEventListener('click', doSend);
    if (c.inputEl) c.inputEl.addEventListener('keydown', (e) => { if (e.key === 'Enter') doSend(); });
    if (c.roomSel) {
      c.roomSel.addEventListener('change', async () => {
        await dispatchWs({
          handler: 'chat',
          event: 'message',
          id: c.id,
          data: JSON.stringify({ type: 'join', room: c.roomSel.value }),
        });
      });
    }
  }

  // Wire HTTP announce.php broadcast
  const announceBtn = document.getElementById('ws-announce-btn');
  const doAnnounce = async () => {
    const text = (announceInput ? announceInput.value : '').trim() || 'Deploy complete! Sent from ordinary HTTP announce.php.';
    if (announceInput) announceInput.value = '';
    await dispatchWs({ handler: 'chat', event: 'announce', data: text });
  };
  if (announceBtn) announceBtn.addEventListener('click', doAnnounce);
  if (announceInput) announceInput.addEventListener('keydown', (e) => { if (e.key === 'Enter') doAnnounce(); });

  // Wire Per-Event Echo client
  const echoSendBtn = document.getElementById('ws-echo-send');
  const echoReopenBtn = document.getElementById('ws-echo-reopen');
  const doEchoSend = async () => {
    if (!echoInput) return;
    if (!echoOpen) {
      echoOpen = true;
      if (echoStatus) { echoStatus.textContent = 'Connected #3'; echoStatus.className = 'pill pill-blue'; }
      await dispatchWs({ handler: 'echo', event: 'open', id: 3 });
    }
    const txt = echoInput.value.trim();
    if (!txt) return;
    echoInput.value = '';
    appendEchoLine(`→ ${txt}`, 'ws-msg-me');
    await dispatchWs({ handler: 'echo', event: 'message', id: 3, data: txt });
  };
  if (echoSendBtn) echoSendBtn.addEventListener('click', doEchoSend);
  if (echoInput) echoInput.addEventListener('keydown', (e) => { if (e.key === 'Enter') doEchoSend(); });
  if (echoReopenBtn) {
    echoReopenBtn.addEventListener('click', async () => {
      echoOpen = true;
      if (echoStatus) { echoStatus.textContent = 'Connected #3'; echoStatus.className = 'pill pill-blue'; }
      await dispatchWs({ handler: 'echo', event: 'open', id: 3 });
    });
  }

  // Reset sandbox button
  const resetBtn = document.getElementById('ws-reset-btn');
  if (resetBtn) resetBtn.addEventListener('click', bootInitialConnections);

  // Code preview tabs (chat.php / echo.php / announce.php)
  document.querySelectorAll('[data-ws-code]').forEach((btn) => {
    btn.addEventListener('click', () => {
      document.querySelectorAll('[data-ws-code]').forEach((b) => b.classList.remove('active'));
      btn.classList.add('active');
      if (codeView) codeView.textContent = CODE_SNIPPETS[btn.dataset.wsCode] || '';
    });
  });
  if (codeView) codeView.textContent = CODE_SNIPPETS.chat;

  let initialized = false;
  return {
    async init() {
      const resp = await fetch('./demos/ws_sandbox-php.txt');
      const src = await resp.text();
      await host.mountFiles({ [scriptPath]: src });
      initialized = true;
    },
    async start() {
      if (initialized && !clients[1].open) {
        await bootInitialConnections();
      }
    },
    stop() {},
  };
}
