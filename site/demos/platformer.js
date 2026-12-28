// Frontend canvas renderer & input driver for Rusty Jump (site/demos/platformer.php).
// 100% of physics, AABB collision, enemies, springs, levels & SQLite3 runs live in PHP 8.5 WASM.

import { retroAudio } from './audio.js';

export function createPlatformerDemo(host) {
  const canvas = document.getElementById('plat-canvas');
  const ctx = canvas.getContext('2d');
  const statScore = document.getElementById('plat-score');
  const statLevel = document.getElementById('plat-level');
  const statLives = document.getElementById('plat-lives');
  const statTime = document.getElementById('plat-time');
  const statPhpMs = document.getElementById('plat-php-ms');
  const statFps = document.getElementById('plat-fps');
  const scoresBody = document.getElementById('plat-scores-body');
  const saveWrap = document.getElementById('plat-save-wrap');
  const nameInput = document.getElementById('plat-name');
  const editorEl = document.getElementById('plat-php-editor');
  const errEl = document.getElementById('plat-php-error');

  let active = false;
  let rafId = 0;
  let inFlight = false;
  let scriptPath = '/www/demos/platformer_v1.php';
  let scriptVersion = 1;
  let originalSource = '';
  let needsReset = false;

  const keys = { left: false, right: false, jump: false };
  let lastWall = performance.now();
  let frameCounter = 0;
  let fpsStart = performance.now();
  let smoothFps = 60;

  function renderLeaderboard(rows) {
    if (!scoresBody || !Array.isArray(rows)) return;
    scoresBody.innerHTML = rows.map((r, i) => `
      <tr>
        <td class="num">#${i + 1}</td>
        <td><strong>${String(r.name).replace(/[<>&]/g, '')}</strong></td>
        <td class="num">${Number(r.score).toLocaleString()}</td>
        <td class="num">${(Number(r.time_ms) / 1000).toFixed(1)}s</td>
      </tr>
    `).join('');
  }

  function drawGear(cx, cy, r, angle) {
    ctx.save();
    ctx.translate(cx, cy);
    ctx.rotate(angle);
    ctx.fillStyle = '#fbbf24';
    ctx.shadowColor = '#f59e0b';
    ctx.shadowBlur = 10;
    for (let i = 0; i < 6; i++) {
      ctx.rotate(Math.PI / 3);
      ctx.fillRect(-3, -r - 2, 6, 5);
    }
    ctx.beginPath();
    ctx.arc(0, 0, r - 1, 0, Math.PI * 2);
    ctx.fill();
    ctx.fillStyle = '#0b1020';
    ctx.beginPath();
    ctx.arc(0, 0, r * 0.4, 0, Math.PI * 2);
    ctx.fill();
    ctx.restore();
  }

  function draw(f, tSec) {
    ctx.save();
    // Night-forge sky gradient
    const grad = ctx.createLinearGradient(0, 0, 0, 480);
    grad.addColorStop(0, '#070b14');
    grad.addColorStop(0.65, '#0f172a');
    grad.addColorStop(1, '#1a1625');
    ctx.fillStyle = grad;
    ctx.fillRect(0, 0, 800, 480);

    // Parallax stars & distant skyline silhouettes
    ctx.fillStyle = 'rgba(148, 184, 232, 0.45)';
    for (let i = 0; i < 48; i++) {
      const sx = ((i * 193 - f.camX * 0.14) % 860 + 860) % 860 - 30;
      const sy = (i * 71) % 260;
      ctx.fillRect(sx, sy, (i % 3 === 0) ? 2 : 1, (i % 3 === 0) ? 2 : 1);
    }
    ctx.fillStyle = 'rgba(21, 30, 49, 0.72)';
    for (let i = 0; i < 16; i++) {
      const bx = ((i * 140 - f.camX * 0.3) % 1400 + 1400) % 1400 - 150;
      const bh = 70 + ((i * 47) % 110);
      ctx.fillRect(bx, 480 - bh, 86, bh);
    }

    if (f.shake > 0.2) {
      ctx.translate((Math.random() - 0.5) * f.shake, (Math.random() - 0.5) * f.shake);
    }
    ctx.translate(-f.camX, 0);

    // Solids & lava
    for (const b of f.solids) {
      const [x, y, w, h, kind] = b;
      if (kind === 1) {
        const lg = ctx.createLinearGradient(x, y, x, y + h);
        lg.addColorStop(0, '#fb923c');
        lg.addColorStop(0.45, '#ea580c');
        lg.addColorStop(1, '#991b1b');
        ctx.fillStyle = lg;
        ctx.fillRect(x, y, w, h);
        // Bubbling lava highlights
        ctx.fillStyle = '#fef08a';
        for (let lx = x + 12; lx < x + w - 12; lx += 44) {
          const wave = Math.sin(tSec * 5 + lx * 0.08) * 3;
          ctx.fillRect(lx, y + 3 + wave, 14, 3);
        }
      } else {
        ctx.fillStyle = '#182236';
        ctx.fillRect(x, y, w, h);
        ctx.fillStyle = '#334669';
        ctx.fillRect(x, y, w, 4);
        ctx.fillStyle = '#f97316';
        ctx.fillRect(x, y, w, 2);
        ctx.strokeStyle = 'rgba(56, 189, 248, 0.14)';
        ctx.strokeRect(x + 0.5, y + 0.5, w - 1, h - 1);
      }
    }

    // Moving platforms
    for (const m of f.movers) {
      ctx.save();
      ctx.shadowColor = '#34d399';
      ctx.shadowBlur = 10;
      ctx.fillStyle = '#065f46';
      ctx.fillRect(m[0], m[1], m[2], m[3]);
      ctx.fillStyle = '#34d399';
      ctx.fillRect(m[0], m[1], m[2], 4);
      ctx.restore();
    }

    // Bounce springs
    for (const sp of f.springs) {
      ctx.fillStyle = '#38bdf8';
      ctx.fillRect(sp[0], sp[1], 28, 6);
      ctx.strokeStyle = '#93c5fd';
      ctx.lineWidth = 2;
      ctx.beginPath();
      ctx.moveTo(sp[0] + 5, sp[1] + 6);
      ctx.lineTo(sp[0] + 22, sp[1] + 10);
      ctx.lineTo(sp[0] + 5, sp[1] + 14);
      ctx.stroke();
    }

    // Goal portal
    const [gx, gy] = f.goal;
    ctx.save();
    ctx.shadowColor = '#34d399';
    ctx.shadowBlur = 18;
    ctx.strokeStyle = '#34d399';
    ctx.lineWidth = 4;
    ctx.strokeRect(gx, gy, 30, 70);
    const pg = ctx.createLinearGradient(gx, gy, gx, gy + 70);
    pg.addColorStop(0, 'rgba(52, 211, 153, 0.65)');
    pg.addColorStop(1, 'rgba(56, 189, 248, 0.35)');
    ctx.fillStyle = pg;
    ctx.fillRect(gx + 3, gy + 3, 24, 64);
    ctx.restore();

    // Spinning Ferric gears
    for (const c of f.coins) {
      const bob = Math.sin(tSec * 4.5 + c[0] * 0.04) * 4;
      drawGear(c[0], c[1] + bob, 9, tSec * 3.2);
    }

    // Patrolling bug enemies
    for (const e of f.enemies) {
      const [ex, ey, dir] = e;
      const hop = Math.abs(Math.sin(tSec * 8 + ex * 0.05)) * 2.5;
      ctx.save();
      ctx.shadowColor = '#f43f5e';
      ctx.shadowBlur = 8;
      ctx.fillStyle = '#e11d48';
      ctx.fillRect(ex, ey - hop, 28, 26);
      ctx.fillStyle = '#fda4af';
      ctx.fillRect(ex + 4, ey - hop - 3, 6, 4);
      ctx.fillRect(ex + 18, ey - hop - 3, 6, 4);
      // Angry eyes
      ctx.fillStyle = '#fff';
      const eo = dir > 0 ? 12 : 4;
      ctx.fillRect(ex + eo, ey + 7 - hop, 5, 6);
      ctx.fillRect(ex + eo + 8, ey + 7 - hop, 5, 6);
      ctx.fillStyle = '#0b0f17';
      ctx.fillRect(ex + eo + (dir > 0 ? 2 : 1), ey + 9 - hop, 2, 3);
      ctx.fillRect(ex + eo + 8 + (dir > 0 ? 2 : 1), ey + 9 - hop, 2, 3);
      ctx.restore();
    }

    // Player character (Ferric Hero)
    const blink = f.invuln > 0 && Math.floor(tSec * 16) % 2 === 0;
    if (!blink) {
      const stretch = f.onGround ? 1.0 : (1.0 + Math.min(0.15, Math.abs(f.vy) / 2800));
      const bw = 26 / stretch;
      const bh = 34 * stretch;
      const bx = f.px + (26 - bw) * 0.5;
      const by = f.py + (34 - bh);

      ctx.save();
      ctx.shadowColor = '#f97316';
      ctx.shadowBlur = 12;
      ctx.fillStyle = '#f97316';
      ctx.fillRect(bx, by, bw, bh);
      // Metallic visor
      ctx.fillStyle = '#e0f2fe';
      const vx = f.facing > 0 ? bx + bw - 13 : bx + 3;
      ctx.fillRect(vx, by + 7, 10, 8);
      ctx.fillStyle = '#0f172a';
      ctx.fillRect(vx + (f.facing > 0 ? 5 : 2), by + 9, 3, 4);
      // Rust chest stripe
      ctx.fillStyle = '#fbbf24';
      ctx.fillRect(bx + 3, by + 20, bw - 6, 4);
      ctx.restore();
    }

    // Particles
    for (const p of f.particles) {
      ctx.globalAlpha = Math.max(0, Math.min(1, p[2]));
      ctx.fillStyle = p[3];
      ctx.fillRect(p[0] - 2.5, p[1] - 2.5, 5, 5);
    }
    ctx.globalAlpha = 1;

    // Popups
    ctx.font = 'bold 13px ui-monospace, monospace';
    ctx.textAlign = 'center';
    for (const pop of f.popups) {
      ctx.globalAlpha = Math.max(0, Math.min(1, pop[3] * 1.4));
      ctx.fillStyle = '#6ee7b7';
      ctx.fillText(pop[2], pop[0], pop[1]);
    }
    ctx.globalAlpha = 1;

    ctx.restore();

    // Screen-space banners
    ctx.textAlign = 'center';
    if (f.banner > 0 && f.mode === 'playing') {
      ctx.globalAlpha = Math.min(1, f.banner);
      ctx.fillStyle = 'rgba(11, 15, 23, 0.78)';
      ctx.fillRect(210, 185, 380, 56);
      ctx.strokeStyle = '#34d399';
      ctx.lineWidth = 2;
      ctx.strokeRect(210, 185, 380, 56);
      ctx.fillStyle = '#e8eef8';
      ctx.font = '800 20px ui-monospace, monospace';
      ctx.fillText(f.levelName, 400, 220);
      ctx.globalAlpha = 1;
    }

    if (f.mode === 'gameover' || f.mode === 'victory') {
      ctx.fillStyle = 'rgba(7, 11, 18, 0.80)';
      ctx.fillRect(0, 0, 800, 480);
      ctx.fillStyle = f.mode === 'victory' ? '#34d399' : '#fb923c';
      ctx.font = '800 38px ui-monospace, monospace';
      ctx.fillText(f.mode === 'victory' ? 'VICTORY! ALL 3 LEVELS CLEAR' : 'RUN ENDED', 400, 198);
      ctx.fillStyle = '#e2e8f0';
      ctx.font = '600 18px ui-monospace, monospace';
      ctx.fillText(`SCORE: ${f.score.toLocaleString()}  •  TIME: ${f.time.toFixed(1)}s`, 400, 242);
      ctx.fillStyle = '#93a4c3';
      ctx.font = '14px system-ui, sans-serif';
      ctx.fillText('Save your run to SQLite3 below, or press R / Restart to run again!', 400, 280);
    }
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
    const dt = Math.min(0.04, Math.max(0.004, (now - lastWall) / 1000));
    lastWall = now;

    const q = `action=tick&dt=${dt.toFixed(4)}&l=${keys.left ? 1 : 0}&r=${keys.right ? 1 : 0}&j=${keys.jump ? 1 : 0}&reset=${needsReset ? 1 : 0}`;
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
      for (const s of (frame.sounds || [])) retroAudio.play(s);
      draw(frame, now / 1000);

      frameCounter++;
      if (now - fpsStart >= 350) {
        smoothFps = Math.round((frameCounter * 1000) / (now - fpsStart));
        frameCounter = 0;
        fpsStart = now;
      }

      if (statScore) statScore.textContent = frame.score.toLocaleString();
      if (statLevel) statLevel.textContent = frame.levelName;
      if (statLives) statLives.textContent = '♥'.repeat(Math.max(0, frame.lives)) || '0';
      if (statTime) statTime.textContent = `${frame.time.toFixed(1)}s`;
      if (statPhpMs) statPhpMs.textContent = `${res.elapsed_ms.toFixed(2)} ms`;
      if (statFps) statFps.textContent = `${smoothFps} FPS`;

      if (frame.scores) renderLeaderboard(frame.scores);
      if (saveWrap) {
        const done = frame.mode === 'gameover' || frame.mode === 'victory';
        saveWrap.style.display = (done && frame.score > 0 && !frame.saved) ? 'flex' : 'none';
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

  window.addEventListener('keydown', (e) => {
    if (!active) return;
    if (e.target && (e.target.tagName === 'TEXTAREA' || e.target.tagName === 'INPUT')) return;
    retroAudio.unlock();
    if (e.code === 'ArrowLeft' || e.code === 'KeyA') { keys.left = true; e.preventDefault(); }
    if (e.code === 'ArrowRight' || e.code === 'KeyD') { keys.right = true; e.preventDefault(); }
    if (e.code === 'Space' || e.code === 'ArrowUp' || e.code === 'KeyW') { keys.jump = true; e.preventDefault(); }
    if (e.code === 'KeyR') { needsReset = true; }
  });
  window.addEventListener('keyup', (e) => {
    if (e.code === 'ArrowLeft' || e.code === 'KeyA') keys.left = false;
    if (e.code === 'ArrowRight' || e.code === 'KeyD') keys.right = false;
    if (e.code === 'Space' || e.code === 'ArrowUp' || e.code === 'KeyW') keys.jump = false;
  });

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
  bindHold('plat-btn-left', 'left');
  bindHold('plat-btn-right', 'right');
  bindHold('plat-btn-jump', 'jump');

  const restartBtn = document.getElementById('plat-restart');
  if (restartBtn) restartBtn.addEventListener('click', () => { retroAudio.unlock(); needsReset = true; });

  const saveBtn = document.getElementById('plat-save-btn');
  if (saveBtn) {
    saveBtn.addEventListener('click', async () => {
      const nm = (nameInput ? nameInput.value : 'RUNNER').trim() || 'RUNNER';
      const res = await host.execScript(scriptPath, `action=save_score&name=${encodeURIComponent(nm)}`);
      const data = JSON.parse(new TextDecoder().decode(new Uint8Array(res.body)));
      renderLeaderboard(data.scores);
      if (saveWrap) saveWrap.style.display = 'none';
      host.toast(`Saved "${nm}" speedrun to WASM SQLite3 database!`);
    });
  }

  const applyBtn = document.getElementById('plat-apply-php');
  if (applyBtn) {
    applyBtn.addEventListener('click', async () => {
      if (!editorEl) return;
      scriptVersion++;
      scriptPath = `/www/demos/platformer_v${scriptVersion}.php`;
      await host.mountFiles({ [scriptPath]: editorEl.value });
      host.toast(`Hot-reloaded ${scriptPath} into ferricphp.wasm OPcache!`);
    });
  }

  const resetPhpBtn = document.getElementById('plat-reset-php');
  if (resetPhpBtn) {
    resetPhpBtn.addEventListener('click', async () => {
      if (!editorEl || !originalSource) return;
      editorEl.value = originalSource;
      scriptVersion++;
      scriptPath = `/www/demos/platformer_v${scriptVersion}.php`;
      await host.mountFiles({ [scriptPath]: originalSource });
      needsReset = true;
      host.toast('Reset Rusty Jump PHP engine to default');
    });
  }

  return {
    async init() {
      const resp = await fetch('./demos/platformer-php.txt');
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
      keys.left = keys.right = keys.jump = false;
      if (rafId) cancelAnimationFrame(rafId);
      rafId = 0;
    },
  };
}
