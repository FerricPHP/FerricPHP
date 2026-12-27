// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//
// The chat page's client: the browser's own WebSocket, talking JSON to
// ws/chat.php (the messages are listed at the top of that file).
'use strict';

const $ = (id) => document.getElementById(id);
let ws = null;

// ws:// or wss:// to the server this page came from.
function wsUrl(path, params) {
  const scheme = location.protocol === 'https:' ? 'wss:' : 'ws:';
  return `${scheme}//${location.host}${path}?${new URLSearchParams(params)}`;
}

function setStatus(text, kind) {
  $('status').textContent = text;
  $('status').className = `status ${kind || ''}`;
}

function setConnected(on) {
  for (const el of document.querySelectorAll('#say *, #switch *')) el.disabled = !on;
  $('login').hidden = on;
}

function clock(t) {
  return new Date(t * 1000).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' });
}

// Adds a message to the log. Text goes in as text nodes, never as HTML.
function add(msg) {
  const li = document.createElement('li');
  li.className = msg.type;
  const time = document.createElement('time');
  time.textContent = clock(msg.time);
  li.append(time, ' ');
  if (msg.type === 'message') {
    const who = document.createElement('b');
    who.textContent = msg.name;
    li.append(who, ' ', msg.text);
  } else if (msg.type === 'announce') {
    li.append('Announcement: ', msg.text);
  } else {
    li.append(msg.text);
  }
  const log = $('log');
  const atEnd = log.scrollHeight - log.scrollTop - log.clientHeight < 40;
  log.append(li);
  if (atEnd) log.scrollTop = log.scrollHeight;
}

function showUsers(names) {
  $('users').replaceChildren(...names.map((name) => {
    const li = document.createElement('li');
    li.textContent = name;
    return li;
  }));
}

function connect(name, room) {
  setStatus('connecting…');
  localStorage.setItem('chat-name', name);
  let opened = false;
  ws = new WebSocket(wsUrl('/chat', { name, room }));
  ws.onopen = () => {
    opened = true;
    setStatus('connected', 'ok');
    setConnected(true);
  };
  ws.onmessage = (e) => {
    const msg = JSON.parse(e.data);
    if (msg.type === 'welcome') {
      $('room-view').hidden = false;
      $('room-title').textContent = `#${msg.room}`;
      $('room').value = msg.room;
      history.replaceState(null, '', `#${msg.room}`);
      $('log').replaceChildren();
      msg.history.forEach(add);
      showUsers(msg.users);
      $('text').focus();
    } else if (msg.type === 'users') {
      showUsers(msg.users);
    } else {
      add(msg);
    }
  };
  // A refused handshake (ws/chat.php's open() returned false) and an
  // unreachable server look the same to a browser: closed before it opened.
  ws.onclose = (e) => {
    setStatus(opened ? `closed: ${e.code}${e.reason ? ` ${e.reason}` : ''}` : 'refused or unreachable', 'bad');
    setConnected(false);
    ws = null;
  };
}

$('login').addEventListener('submit', (e) => {
  e.preventDefault();
  if (!ws) connect($('name').value.trim(), $('room').value.trim());
});

$('say').addEventListener('submit', (e) => {
  e.preventDefault();
  const text = $('text').value.trim();
  if (text && ws) {
    ws.send(JSON.stringify({ type: 'say', text }));
    $('text').value = '';
  }
});

$('switch').addEventListener('submit', (e) => {
  e.preventDefault();
  if (ws) ws.send(JSON.stringify({ type: 'join', room: $('new-room').value.trim() }));
  $('new-room').value = '';
});

$('name').value = localStorage.getItem('chat-name') || '';
if (/^#[a-z0-9_-]{1,20}$/.test(location.hash)) $('room').value = location.hash.slice(1);
setConnected(false);
($('name').value ? $('room') : $('name')).focus();
