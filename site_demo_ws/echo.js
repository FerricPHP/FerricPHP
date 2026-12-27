// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//
// The echo page's client, for ws/echo.php.
'use strict';

const $ = (id) => document.getElementById(id);
let ws = null;

const hex = (bytes) => Array.from(bytes, (b) => b.toString(16).padStart(2, '0')).join(' ');

function setStatus(text, kind) {
  $('status').textContent = text;
  $('status').className = `status ${kind || ''}`;
}

function log(arrow, text) {
  const li = document.createElement('li');
  li.textContent = `${arrow} ${text}`;
  $('log').prepend(li);
}

function setConnected(on) {
  $('connect').disabled = on;
  for (const el of document.querySelectorAll('#binary, #close, #send *')) el.disabled = !on;
  if (on) $('text').focus();
}

$('connect').addEventListener('click', () => {
  const scheme = location.protocol === 'https:' ? 'wss:' : 'ws:';
  ws = new WebSocket(`${scheme}//${location.host}/echo`);
  ws.binaryType = 'arraybuffer';
  setStatus('connecting…');
  ws.onopen = () => {
    setStatus('connected', 'ok');
    setConnected(true);
  };
  ws.onmessage = (e) => {
    log('←', typeof e.data === 'string' ? e.data : `binary: ${hex(new Uint8Array(e.data))}`);
  };
  ws.onclose = (e) => {
    log('×', `closed: ${e.code}${e.reason ? ` ${e.reason}` : ''}`);
    setStatus('not connected');
    setConnected(false);
    ws = null;
  };
});

$('send').addEventListener('submit', (e) => {
  e.preventDefault();
  const text = $('text').value;
  if (ws && text !== '') {
    ws.send(text);
    log('→', text);
    $('text').value = '';
  }
});

$('binary').addEventListener('click', () => {
  const bytes = crypto.getRandomValues(new Uint8Array(8));
  ws.send(bytes);
  log('→', `binary: ${hex(bytes)}`);
});

$('close').addEventListener('click', () => ws.close(1000, 'bye from the browser'));
