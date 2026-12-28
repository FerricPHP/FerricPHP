// Frontend canvas renderer & input driver for Ferric Invaders (site/demos/invaders.php).
// Zero game logic lives here — PHP 8.5 inside ferricphp.wasm simulates every frame.

import { retroAudio } from './audio.js';

// Classic 8x8 / 11x8 pixel art bitmaps for 3 alien classes (2 animation frames each)
const SPRITES = {
  0: [ // Squid (30 pts)
    ['...11...', '..1111..', '.111111.', '11.11.11', '11111111', '..1..1..', '.1.11.1.', '1.1..1.1'],
    ['...11...', '..1111..', '.111111.', '11.11.11', '11111111', '.1.11.1.', '1......1', '.1....1.'],
  ],
  1: [ // Crab (20 pts)
    ['..1.....1..', '...1...1...', '..1111111..', '.11.111.11.', '11111111111', '1.1111111.1', '1.1.....1.1', '...11.11...'],
    ['..1.....1..', '1..1...1..1', '1.1111111.1', '111.111.111', '11111111111', '.111111111.', '..1.....1..', '.1.......1.'],
  ],
  2: [ // Octopus (10 pts)
    ['....1111....', '.1111111111.', '111111111111', '111..11..111', '111111111111', '...11..11...', '..11.11.11..', '11........11'],
    ['....1111....', '.1111111111.', '111111111111', '111..11..111', '111111111111', '..111..111..', '.11..11..11.', '..11....11..'],
  ],
};
const ALIEN_COLORS = ['#fbbf24', '#fb923c', '#34d399'];

export function createInvadersDemo(host) {
  const canvas = document.getElementById('inv-canvas');
  const ctx = canvas.getContext('2d');
  const statScore = document.getElementById('inv-score');
  const statWave = document.getElementById('inv-wave');
  const statLives = document.getElementById('inv-lives');
  const statPhpMs = document.getElementById('inv-php-ms');
  const statFps = document.getElementById('inv-fps');
  const scoresBody = document.getElementById('inv-scores-body');
  const saveWrap = document.getElementById('inv-save-wrap');
  const nameInput = document.getElementById('inv-name');
  const editorEl = document.getElementById('inv-php-editor');
  const errEl = document.getElementById('inv-php-error');

  let active = false;
  let rafId = 0;
  let inFlight = false;
  let scriptPath = '/www/demos/invaders_v1.php';
  let scriptVersion = 1;
  let originalSource = '';
  let needsReset = false;

  const keys = { left: false, right: false, fire: false };
  let lastWall = performance.now();
  let frameCounter = 0;
  let fpsStart = performance.now();
  let smoothFps = 60;
  let lastFrame = null;

  // Deterministic twinkling background stars
  const bgStars = Array.from({ length: 70 }, (_, i) => ({
    x: ((i * 197 + 43) % 800),
    y: ((i * 131 + 19) % 540),
    r: (i % 3 === 0) ? 1.7 : 1.0,
    p: i * 0.7,
  }));

  function drawBitmap(rows, cx, cy, px, color) {
    const h = rows.length;
    const w = rows[0].length;
    const ox = cx - (w * px) / 2;
    const oy = cy - (h * px) / 2;
    ctx.fillStyle = color;
    for (let r = 0; r < h; r++) {
      const line = rows[r];
      for (let c = 0; c < w; c++) {
        if (line[c] === '1') {
          ctx.fillRect(ox + c * px, oy + r * px, px, px);
        }
      }
    }
  }

  function renderLeaderboard(rows) {
    if (!scoresBody || !Array.isArray(rows)) return;
    scoresBody.innerHTML = rows.map((r, i) => `
      <tr>
        <td class="num">#${i + 1}</td>
        <td><strong>${String(r.name).replace(/[<>&]/g, '')}</strong></td>
        <td class="num">${Number(r.score).toLocaleString()}</td>
        <td class="num">W${Number(r.wave)}</td>
      </tr>
    `).join('');
  }

  function draw(frame, nowSec) {
    ctx.save();
    ctx.fillStyle = '#070b12';
    ctx.fillRect(0, 0, 800, 540);

    // Subtle screen shake
    if (frame.shake > 0.2) {
      const sx = (Math.random() - 0.5) * frame.shake * 1.3;
      const sy = (Math.random() - 0.5) * frame.shake * 1.3;
      ctx.translate(sx, sy);
    }

    // Starfield
    for (const s of bgStars) {
      const a = 0.25 + 0.45 * Math.sin(nowSec * 2.2 + s.p);
      ctx.fillStyle = `rgba(148, 184, 232, ${a.toFixed(2)})`;
      ctx.fillRect(s.x, s.y, s.r, s.r);
    }

    // Ground horizon line
    ctx.strokeStyle = 'rgba(52, 211, 153, 0.35)';
    ctx.lineWidth = 2;
    ctx.beginPath();
    ctx.moveTo(20, 514);
    ctx.lineTo(780, 514);
    ctx.stroke();

    // Destructible shields
    for (const sh of frame.shields) {
      ctx.fillStyle = sh[2] >= 2 ? '#10b981' : '#059669';
      ctx.fillRect(sh[0], sh[1], 8, 7);
      if (sh[2] === 1) {
        ctx.fillStyle = '#070b12';
        ctx.fillRect(sh[0] + 2, sh[1] + 2, 3, 3);
      }
    }

    // Mystery UFO
    if (frame.ufo) {
      const [ux] = frame.ufo;
      ctx.save();
      ctx.shadowColor = '#f43f5e';
      ctx.shadowBlur = 12;
      ctx.fillStyle = '#f43f5e';
      ctx.beginPath();
      ctx.ellipse(ux, 38, 24, 9, 0, 0, Math.PI * 2);
      ctx.fill();
      ctx.fillStyle = '#fda4af';
      ctx.beginPath();
      ctx.ellipse(ux, 33, 12, 6, 0, Math.PI, Math.PI * 2);
      ctx.fill();
      ctx.restore();
    }

    // Alien armada
    for (const al of frame.aliens) {
      const [ax, ay, kind] = al;
      const bmp = SPRITES[kind][frame.anim & 1];
      drawBitmap(bmp, ax, ay, 3, ALIEN_COLORS[kind]);
    }

    // Player laser cannon
    const blink = frame.invuln > 0 && Math.floor(nowSec * 16) % 2 === 0;
    if (!blink && frame.mode === 'playing') {
      const px = frame.px;
      ctx.save();
      ctx.shadowColor = '#38bdf8';
      ctx.shadowBlur = 10;
      ctx.fillStyle = '#38bdf8';
      ctx.fillRect(px - 20, 488, 40, 12);
      ctx.fillStyle = '#e0f2fe';
      ctx.fillRect(px - 12, 482, 24, 8);
      ctx.fillStyle = '#f97316';
      ctx.fillRect(px - 3, 474, 6, 10);
      ctx.restore();
    }

    // Player lasers
    ctx.save();
    ctx.shadowColor = '#38bdf8';
    ctx.shadowBlur = 8;
    ctx.fillStyle = '#7dd3fc';
    for (const b of frame.pBullets) {
      ctx.fillRect(b[0] - 2, b[1] - 10, 4, 15);
    }
    ctx.restore();

    // Enemy plasma bolts
    ctx.save();
    ctx.shadowColor = '#f97316';
    ctx.shadowBlur = 8;
    ctx.fillStyle = '#fb923c';
    for (const b of frame.eBullets) {
      const zig = Math.sin(nowSec * 28 + b[1] * 0.2) * 2.5;
      ctx.fillRect(b[0] - 2 + zig, b[1] - 6, 4, 12);
    }
    ctx.restore();

    // Particles
    for (const p of frame.particles) {
      ctx.globalAlpha = Math.max(0, Math.min(1, p[2]));
      ctx.fillStyle = p[3];
      ctx.fillRect(p[0] - 2, p[1] - 2, 4, 4);
    }
    ctx.globalAlpha = 1;

    // Score popups
    ctx.font = 'bold 13px ui-monospace, monospace';
    ctx.textAlign = 'center';
    for (const pop of frame.popups) {
      ctx.globalAlpha = Math.max(0, Math.min(1, pop[3] * 1.4));
      ctx.fillStyle = '#fef08a';
      ctx.fillText(pop[2], pop[0], pop[1]);
    }
    ctx.globalAlpha = 1;

    // Wave banner
    if (frame.waveBanner > 0) {
      ctx.globalAlpha = Math.min(1, frame.waveBanner);
      ctx.fillStyle = 'rgba(11, 15, 23, 0.72)';
      ctx.fillRect(250, 218, 300, 56);
      ctx.strokeStyle = '#f97316';
      ctx.lineWidth = 2;
      ctx.strokeRect(250, 218, 300, 56);
      ctx.fillStyle = '#fed7aa';
      ctx.font = '800 22px ui-monospace, monospace';
      ctx.fillText(`WAVE ${frame.wave}`, 400, 253);
      ctx.globalAlpha = 1;
    }

    // Game Over overlay
    if (frame.mode === 'gameover') {
      ctx.fillStyle = 'rgba(7, 11, 18, 0.78)';
      ctx.fillRect(0, 0, 800, 540);
      ctx.fillStyle = '#fb923c';
      ctx.font = '800 40px ui-monospace, monospace';
      ctx.fillText('GAME OVER', 400, 228);
      ctx.fillStyle = '#e2e8f0';
      ctx.font = '600 18px ui-monospace, monospace';
      ctx.fillText(`FINAL SCORE: ${frame.score.toLocaleString()}  •  WAVE ${frame.wave}`, 400, 272);
      ctx.fillStyle = '#93a4c3';
      ctx.font = '14px system-ui, sans-serif';
      ctx.fillText('Save your score to SQLite3 below, or press R / Restart to play again!', 400, 310);
    }

    ctx.restore();
  }

  async function refreshScores() {
    const res = await host.execScript(scriptPath, 'action=scores');
    const data = JSON.parse(new TextDecoder().decode(new Uint8Array(res.body)));
    renderLeaderboard(data.scores);
  }

  async function step() {
    if (!active) return;
    rafId = requestAnimationFrame(step);
    if (inFlight) return;
    inFlight = true;

    const now = performance.now();
    const dt = Math.min(0.045, Math.max(0.004, (now - lastWall) / 1000));
    lastWall = now;

    const q = `action=tick&dt=${dt.toFixed(4)}&l=${keys.left ? 1 : 0}&r=${keys.right ? 1 : 0}&f=${keys.fire ? 1 : 0}&reset=${needsReset ? 1 : 0}`;
    needsReset = false;

    try {
      const res = await host.execScript(scriptPath, q);
      if (res.stderr && errEl) {
        errEl.textContent = res.stderr.trim();
        errEl.style.display = 'block';
      } else if (errEl) {
        errEl.style.display = 'none';
      }
      const frame = JSON.parse(new TextDecoder().decode(new Uint8Array(res.body)));
      lastFrame = frame;

      for (const s of (frame.sounds || [])) retroAudio.play(s);
      draw(frame, now / 1000);

      frameCounter++;
      if (now - fpsStart >= 350) {
        smoothFps = Math.round((frameCounter * 1000) / (now - fpsStart));
        frameCounter = 0;
        fpsStart = now;
      }

      if (statScore) statScore.textContent = frame.score.toLocaleString();
      if (statWave) statWave.textContent = `Wave ${frame.wave}`;
      if (statLives) statLives.textContent = '♥'.repeat(Math.max(0, frame.lives)) || '0';
      if (statPhpMs) statPhpMs.textContent = `${res.elapsed_ms.toFixed(2)} ms`;
      if (statFps) statFps.textContent = `${smoothFps} FPS`;

      if (frame.scores) renderLeaderboard(frame.scores);
      if (saveWrap) {
        saveWrap.style.display = (frame.mode === 'gameover' && frame.score > 0 && !frame.saved) ? 'flex' : 'none';
      }
    } catch (e) {
      if (errEl) {
        errEl.textContent = String(e.message || e);
        errEl.style.display = 'block';
      }
    } finally {
      inFlight = false;
    }
  }

  // Keyboard bindings (active only when this tab is shown and not typing in inputs)
  window.addEventListener('keydown', (e) => {
    if (!active) return;
    if (e.target && (e.target.tagName === 'TEXTAREA' || e.target.tagName === 'INPUT')) return;
    retroAudio.unlock();
    if (e.code === 'ArrowLeft' || e.code === 'KeyA') { keys.left = true; e.preventDefault(); }
    if (e.code === 'ArrowRight' || e.code === 'KeyD') { keys.right = true; e.preventDefault(); }
    if (e.code === 'Space' || e.code === 'ArrowUp' || e.code === 'KeyW') { keys.fire = true; e.preventDefault(); }
    if (e.code === 'KeyR') { needsReset = true; }
  });
  window.addEventListener('keyup', (e) => {
    if (e.code === 'ArrowLeft' || e.code === 'KeyA') keys.left = false;
    if (e.code === 'ArrowRight' || e.code === 'KeyD') keys.right = false;
    if (e.code === 'Space' || e.code === 'ArrowUp' || e.code === 'KeyW') keys.fire = false;
  });

  // On-screen touch/mouse arcade buttons
  const bindHold = (id, key) => {
    const el = document.getElementById(id);
    if (!el) return;
    const on = (e) => { e.preventDefault(); retroAudio.unlock(); keys[key] = true; };
    const off = () => { keys[key] = false; };
    el.addEventListener('pointerdown', on);
    el.addEventListener('pointerup', off);
    el.addEventListener('pointerleave', off);
    el.addEventListener('pointercancel', off);
  };
  bindHold('inv-btn-left', 'left');
  bindHold('inv-btn-right', 'right');
  bindHold('inv-btn-fire', 'fire');

  const restartBtn = document.getElementById('inv-restart');
  if (restartBtn) restartBtn.addEventListener('click', () => { retroAudio.unlock(); needsReset = true; });

  const saveBtn = document.getElementById('inv-save-btn');
  if (saveBtn) {
    saveBtn.addEventListener('click', async () => {
      const nm = (nameInput ? nameInput.value : 'PILOT').trim() || 'PILOT';
      const res = await host.execScript(scriptPath, `action=save_score&name=${encodeURIComponent(nm)}`);
      const data = JSON.parse(new TextDecoder().decode(new Uint8Array(res.body)));
      renderLeaderboard(data.scores);
      if (saveWrap) saveWrap.style.display = 'none';
      host.toast(`Saved "${nm}" to WASM SQLite3 database!`);
    });
  }

  const applyBtn = document.getElementById('inv-apply-php');
  if (applyBtn) {
    applyBtn.addEventListener('click', async () => {
      if (!editorEl) return;
      scriptVersion++;
      scriptPath = `/www/demos/invaders_v${scriptVersion}.php`;
      await host.mountFiles({ [scriptPath]: editorEl.value });
      host.toast(`Hot-reloaded ${scriptPath} into ferricphp.wasm OPcache!`);
    });
  }

  const resetPhpBtn = document.getElementById('inv-reset-php');
  if (resetPhpBtn) {
    resetPhpBtn.addEventListener('click', async () => {
      if (!editorEl || !originalSource) return;
      editorEl.value = originalSource;
      scriptVersion++;
      scriptPath = `/www/demos/invaders_v${scriptVersion}.php`;
      await host.mountFiles({ [scriptPath]: originalSource });
      needsReset = true;
      host.toast('Reset Space Invaders PHP engine to default');
    });
  }

  return {
    async init() {
      const resp = await fetch('./demos/invaders-php.txt');
      originalSource = await resp.text();
      if (editorEl) editorEl.value = originalSource;
      await host.mountFiles({ [scriptPath]: originalSource });
      await refreshScores();
    },
    start() {
      if (active) return;
      active = true;
      lastWall = performance.now();
      fpsStart = lastWall;
      frameCounter = 0;
      rafId = requestAnimationFrame(step);
    },
    stop() {
      active = false;
      keys.left = keys.right = keys.fire = false;
      if (rafId) cancelAnimationFrame(rafId);
      rafId = 0;
    },
  };
}
