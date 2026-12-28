// WebGL2 frontend driver for site/demos/webgl3d.php running inside ferricphp.wasm.
// Receives raw binary Float32 vertex/normal/color + Uint32 index + glowing particle
// buffers packed by PHP 8.5 every frame and renders them on the GPU with Blinn-Phong
// specular lighting, Fresnel rim glow, wireframe overlay, and interactive orbit camera.

export function createWebGL3DDemo(host) {
  const canvas = document.getElementById('webgl-canvas');
  const gl = canvas.getContext('webgl2', { antialias: true, alpha: false, powerPreference: 'high-performance' });
  const fallbackEl = document.getElementById('webgl-fallback');
  const sparkCanvas = document.getElementById('webgl-sparkline');
  const sparkCtx = sparkCanvas ? sparkCanvas.getContext('2d') : null;

  const statFps = document.getElementById('gl-fps');
  const statPhpMs = document.getElementById('gl-php-ms');
  const statTris = document.getElementById('gl-tris');
  const statBytes = document.getElementById('gl-bytes');
  const editorEl = document.getElementById('gl-php-editor');
  const errEl = document.getElementById('gl-php-error');

  let active = false;
  let rafId = 0;
  let inFlight = false;
  let scriptPath = '/www/demos/webgl3d_v1.php';
  let scriptVersion = 1;
  let originalSource = '';

  let scene = 'torus';
  let detail = 2;
  let morph = 1.0;
  let wireframe = false;
  let autoSpin = true;
  let needsReset = false;

  // Orbit camera state
  let yaw = 0.55;
  let pitch = 0.34;
  let distance = 6.4;
  let dragging = false;
  let lastX = 0;
  let lastY = 0;

  let simTime = 0;
  let lastWall = performance.now();
  let frameCounter = 0;
  let fpsWindowStart = performance.now();
  let smoothFps = 60;
  const phpHistory = [];

  if (!gl) {
    if (fallbackEl) fallbackEl.style.display = 'flex';
    return {
      start() {},
      stop() {},
      async init() {},
    };
  }

  // --- Shaders ---
  const MESH_VS = `#version 300 es
    precision highp float;
    layout(location = 0) in vec3 aPos;
    layout(location = 1) in vec3 aNorm;
    layout(location = 2) in vec3 aCol;

    uniform mat4 uViewProj;
    out vec3 vWorldPos;
    out vec3 vNorm;
    out vec3 vCol;

    void main() {
      vWorldPos = aPos;
      vNorm = normalize(aNorm);
      vCol = aCol;
      gl_Position = uViewProj * vec4(aPos, 1.0);
    }
  `;

  const MESH_FS = `#version 300 es
    precision highp float;
    in vec3 vWorldPos;
    in vec3 vNorm;
    in vec3 vCol;

    uniform vec3 uCamPos;
    uniform vec3 uLight1Pos;
    uniform vec3 uLight1Col;
    uniform vec3 uLight2Pos;
    uniform vec3 uLight2Col;
    uniform vec3 uAmbient;
    uniform float uSpecPow;
    uniform float uWireMode;

    out vec4 outColor;

    void main() {
      if (uWireMode > 0.5) {
        outColor = vec4(mix(vCol, vec3(0.45, 0.92, 1.0), 0.45), 0.72);
        return;
      }
      vec3 N = normalize(vNorm);
      if (!gl_FrontFacing) N = -N;
      vec3 V = normalize(uCamPos - vWorldPos);

      // Light 1 (Blinn-Phong)
      vec3 L1 = normalize(uLight1Pos - vWorldPos);
      float d1 = length(uLight1Pos - vWorldPos);
      float att1 = 1.0 / (1.0 + 0.045 * d1 * d1);
      float diff1 = max(dot(N, L1), 0.0);
      vec3 H1 = normalize(L1 + V);
      float spec1 = pow(max(dot(N, H1), 0.0), uSpecPow);

      // Light 2 (Cool Rim Light)
      vec3 L2 = normalize(uLight2Pos - vWorldPos);
      float d2 = length(uLight2Pos - vWorldPos);
      float att2 = 1.0 / (1.0 + 0.04 * d2 * d2);
      float diff2 = max(dot(N, L2), 0.0);
      vec3 H2 = normalize(L2 + V);
      float spec2 = pow(max(dot(N, H2), 0.0), uSpecPow * 0.75);

      // Hemisphere sky/ground ambient + Fresnel edge glow
      float hemi = 0.5 + 0.5 * N.y;
      vec3 amb = mix(uAmbient * 0.65, uAmbient * 1.45, hemi) * vCol;
      float fresnel = pow(1.0 - max(dot(N, V), 0.0), 3.2);

      vec3 col = amb
        + vCol * (uLight1Col * diff1 * att1 * 1.65 + uLight2Col * diff2 * att2 * 1.35)
        + uLight1Col * spec1 * att1 * 0.85
        + uLight2Col * spec2 * att2 * 0.65
        + mix(uLight1Col, uLight2Col, 0.55) * fresnel * 0.38;

      // Subtle atmospheric depth fog into dark slate
      float camDist = length(uCamPos - vWorldPos);
      float fog = clamp((camDist - 8.5) / 14.0, 0.0, 0.75);
      col = mix(col, vec3(0.043, 0.059, 0.090), fog);

      // Filmic tone-mapping + gamma
      col = col / (col + vec3(0.68));
      col = pow(max(col, 0.0), vec3(1.0 / 2.15));
      outColor = vec4(col, 1.0);
    }
  `;

  const POINT_VS = `#version 300 es
    precision highp float;
    layout(location = 0) in vec3 aPos;
    layout(location = 1) in vec3 aCol;
    layout(location = 2) in float aSize;

    uniform mat4 uViewProj;
    uniform float uPixelRatio;
    out vec3 vCol;

    void main() {
      vCol = aCol;
      vec4 clip = uViewProj * vec4(aPos, 1.0);
      gl_Position = clip;
      gl_PointSize = clamp((aSize * 7.5 * uPixelRatio) / max(clip.w, 0.6), 2.0, 28.0);
    }
  `;

  const POINT_FS = `#version 300 es
    precision highp float;
    in vec3 vCol;
    out vec4 outColor;
    void main() {
      vec2 p = gl_PointCoord * 2.0 - 1.0;
      float r2 = dot(p, p);
      if (r2 > 1.0) discard;
      float core = exp(-r2 * 3.6);
      outColor = vec4(vCol * (0.65 + 0.9 * core), core * 0.92);
    }
  `;

  const GRID_VS = `#version 300 es
    precision highp float;
    layout(location = 0) in vec3 aPos;
    uniform mat4 uViewProj;
    out vec3 vPos;
    void main() {
      vPos = aPos;
      gl_Position = uViewProj * vec4(aPos, 1.0);
    }
  `;

  const GRID_FS = `#version 300 es
    precision highp float;
    in vec3 vPos;
    out vec4 outColor;
    void main() {
      float d = length(vPos.xz);
      float fade = clamp(1.0 - d / 9.0, 0.0, 1.0);
      outColor = vec4(0.22, 0.34, 0.52, fade * 0.28);
    }
  `;

  function compileProgram(vsSrc, fsSrc) {
    const compile = (type, src) => {
      const sh = gl.createShader(type);
      gl.shaderSource(sh, src);
      gl.compileShader(sh);
      if (!gl.getShaderParameter(sh, gl.COMPILE_STATUS)) {
        throw new Error(gl.getShaderInfoLog(sh) || 'Shader compile failed');
      }
      return sh;
    };
    const prog = gl.createProgram();
    gl.attachShader(prog, compile(gl.VERTEX_SHADER, vsSrc));
    gl.attachShader(prog, compile(gl.FRAGMENT_SHADER, fsSrc));
    gl.linkProgram(prog);
    if (!gl.getProgramParameter(prog, gl.LINK_STATUS)) {
      throw new Error(gl.getProgramInfoLog(prog) || 'Program link failed');
    }
    return prog;
  }

  const meshProg = compileProgram(MESH_VS, MESH_FS);
  const pointProg = compileProgram(POINT_VS, POINT_FS);
  const gridProg = compileProgram(GRID_VS, GRID_FS);

  // Uniform locations
  const uMesh = {
    viewProj: gl.getUniformLocation(meshProg, 'uViewProj'),
    camPos: gl.getUniformLocation(meshProg, 'uCamPos'),
    l1Pos: gl.getUniformLocation(meshProg, 'uLight1Pos'),
    l1Col: gl.getUniformLocation(meshProg, 'uLight1Col'),
    l2Pos: gl.getUniformLocation(meshProg, 'uLight2Pos'),
    l2Col: gl.getUniformLocation(meshProg, 'uLight2Col'),
    ambient: gl.getUniformLocation(meshProg, 'uAmbient'),
    specPow: gl.getUniformLocation(meshProg, 'uSpecPow'),
    wireMode: gl.getUniformLocation(meshProg, 'uWireMode'),
  };
  const uPt = {
    viewProj: gl.getUniformLocation(pointProg, 'uViewProj'),
    pixelRatio: gl.getUniformLocation(pointProg, 'uPixelRatio'),
  };
  const uGrid = {
    viewProj: gl.getUniformLocation(gridProg, 'uViewProj'),
  };

  // Mesh VAO + buffers
  const meshVao = gl.createVertexArray();
  const meshVbo = gl.createBuffer();
  const meshEbo = gl.createBuffer();
  const wireEbo = gl.createBuffer();
  gl.bindVertexArray(meshVao);
  gl.bindBuffer(gl.ARRAY_BUFFER, meshVbo);
  gl.enableVertexAttribArray(0);
  gl.vertexAttribPointer(0, 3, gl.FLOAT, false, 36, 0);
  gl.enableVertexAttribArray(1);
  gl.vertexAttribPointer(1, 3, gl.FLOAT, false, 36, 12);
  gl.enableVertexAttribArray(2);
  gl.vertexAttribPointer(2, 3, gl.FLOAT, false, 36, 24);
  gl.bindBuffer(gl.ELEMENT_ARRAY_BUFFER, meshEbo);

  // Point VAO + buffer
  const ptVao = gl.createVertexArray();
  const ptVbo = gl.createBuffer();
  gl.bindVertexArray(ptVao);
  gl.bindBuffer(gl.ARRAY_BUFFER, ptVbo);
  gl.enableVertexAttribArray(0);
  gl.vertexAttribPointer(0, 3, gl.FLOAT, false, 28, 0);
  gl.enableVertexAttribArray(1);
  gl.vertexAttribPointer(1, 3, gl.FLOAT, false, 28, 12);
  gl.enableVertexAttribArray(2);
  gl.vertexAttribPointer(2, 1, gl.FLOAT, false, 28, 24);

  // Floor reference grid VAO
  const gridVerts = [];
  for (let i = -8; i <= 8; i++) {
    gridVerts.push(i, -2.4, -8, i, -2.4, 8);
    gridVerts.push(-8, -2.4, i, 8, -2.4, i);
  }
  const gridVao = gl.createVertexArray();
  const gridVbo = gl.createBuffer();
  gl.bindVertexArray(gridVao);
  gl.bindBuffer(gl.ARRAY_BUFFER, gridVbo);
  gl.bufferData(gl.ARRAY_BUFFER, new Float32Array(gridVerts), gl.STATIC_DRAW);
  gl.enableVertexAttribArray(0);
  gl.vertexAttribPointer(0, 3, gl.FLOAT, false, 12, 0);
  gl.bindVertexArray(null);

  // --- Minimal 4x4 matrix math for camera ---
  function perspective(fovRad, aspect, near, far) {
    const f = 1.0 / Math.tan(fovRad * 0.5);
    const nf = 1.0 / (near - far);
    return new Float32Array([
      f / aspect, 0, 0, 0,
      0, f, 0, 0,
      0, 0, (far + near) * nf, -1,
      0, 0, 2 * far * near * nf, 0,
    ]);
  }

  function lookAt(eye, target, up) {
    let zx = eye[0] - target[0], zy = eye[1] - target[1], zz = eye[2] - target[2];
    let zLen = Math.hypot(zx, zy, zz) || 1;
    zx /= zLen; zy /= zLen; zz /= zLen;

    let xx = up[1] * zz - up[2] * zy;
    let xy = up[2] * zx - up[0] * zz;
    let xz = up[0] * zy - up[1] * zx;
    let xLen = Math.hypot(xx, xy, xz) || 1;
    xx /= xLen; xy /= xLen; xz /= xLen;

    const yx = zy * xz - zz * xy;
    const yy = zz * xx - zx * xz;
    const yz = zx * xy - zy * xx;

    return new Float32Array([
      xx, yx, zx, 0,
      xy, yy, zy, 0,
      xz, yz, zz, 0,
      -(xx * eye[0] + xy * eye[1] + xz * eye[2]),
      -(yx * eye[0] + yy * eye[1] + yz * eye[2]),
      -(zx * eye[0] + zy * eye[1] + zz * eye[2]),
      1,
    ]);
  }

  function mulMat4(a, b) {
    const out = new Float32Array(16);
    for (let c = 0; c < 4; c++) {
      for (let r = 0; r < 4; r++) {
        out[c * 4 + r] =
          a[0 * 4 + r] * b[c * 4 + 0] +
          a[1 * 4 + r] * b[c * 4 + 1] +
          a[2 * 4 + r] * b[c * 4 + 2] +
          a[3 * 4 + r] * b[c * 4 + 3];
      }
    }
    return out;
  }

  function resizeCanvas() {
    const dpr = Math.min(window.devicePixelRatio || 1, 2);
    const rect = canvas.getBoundingClientRect();
    const w = Math.max(320, Math.round(rect.width * dpr));
    const h = Math.max(240, Math.round(rect.height * dpr));
    if (canvas.width !== w || canvas.height !== h) {
      canvas.width = w;
      canvas.height = h;
    }
    return dpr;
  }

  function drawSparkline(ms) {
    phpHistory.push(ms);
    if (phpHistory.length > 72) phpHistory.shift();
    if (!sparkCtx) return;
    const w = sparkCanvas.width;
    const h = sparkCanvas.height;
    sparkCtx.clearRect(0, 0, w, h);
    sparkCtx.fillStyle = '#090d14';
    sparkCtx.fillRect(0, 0, w, h);

    // 16.6ms 60fps budget line
    const maxMs = Math.max(16.7, ...phpHistory, 6);
    const budgetY = h - (16.67 / maxMs) * (h - 6) - 3;
    sparkCtx.strokeStyle = 'rgba(249,115,22,0.35)';
    sparkCtx.setLineDash([3, 3]);
    sparkCtx.beginPath();
    sparkCtx.moveTo(0, budgetY);
    sparkCtx.lineTo(w, budgetY);
    sparkCtx.stroke();
    sparkCtx.setLineDash([]);

    sparkCtx.strokeStyle = '#34d399';
    sparkCtx.lineWidth = 1.6;
    sparkCtx.beginPath();
    phpHistory.forEach((v, i) => {
      const x = (i / Math.max(1, phpHistory.length - 1)) * w;
      const y = h - (Math.min(v, maxMs) / maxMs) * (h - 6) - 3;
      if (i === 0) sparkCtx.moveTo(x, y);
      else sparkCtx.lineTo(x, y);
    });
    sparkCtx.stroke();
  }

  function renderFrame(buf) {
    if (buf.byteLength < 80) return { tris: 0 };
    const dv = new DataView(buf);
    const magic = dv.getUint32(0, true);
    if (magic !== 0x33445048) return { tris: 0 };

    const vertCount = dv.getUint32(4, true);
    const idxCount = dv.getUint32(8, true);
    const ptCount = dv.getUint32(12, true);
    const uArr = new Float32Array(buf, 16, 16);

    let off = 80;
    const vertBytes = vertCount * 9 * 4;
    const idxBytes = idxCount * 4;
    const ptBytes = ptCount * 7 * 4;
    if (off + vertBytes + idxBytes + ptBytes > buf.byteLength) return { tris: 0 };

    const verts = new Float32Array(buf, off, vertCount * 9);
    off += vertBytes;
    const idxs = new Uint32Array(buf, off, idxCount);
    off += idxBytes;
    const pts = new Float32Array(buf, off, ptCount * 7);

    const dpr = resizeCanvas();
    gl.viewport(0, 0, canvas.width, canvas.height);
    gl.clearColor(0.043, 0.059, 0.090, 1.0);
    gl.clear(gl.COLOR_BUFFER_BIT | gl.DEPTH_BUFFER_BIT);

    const camX = Math.cos(pitch) * Math.sin(yaw) * distance;
    const camY = Math.sin(pitch) * distance;
    const camZ = Math.cos(pitch) * Math.cos(yaw) * distance;
    const proj = perspective(0.86, canvas.width / canvas.height, 0.1, 80.0);
    const view = lookAt([camX, camY, camZ], [0, 0, 0], [0, 1, 0]);
    const viewProj = mulMat4(proj, view);

    gl.enable(gl.DEPTH_TEST);
    gl.depthFunc(gl.LEQUAL);

    // 1. Subtle floor reference grid
    gl.enable(gl.BLEND);
    gl.blendFunc(gl.SRC_ALPHA, gl.ONE_MINUS_SRC_ALPHA);
    gl.useProgram(gridProg);
    gl.uniformMatrix4fv(uGrid.viewProj, false, viewProj);
    gl.bindVertexArray(gridVao);
    gl.drawArrays(gl.LINES, 0, gridVerts.length / 3);

    // 2. Main 3D mesh computed in PHP
    if (vertCount > 0 && idxCount > 0) {
      gl.disable(gl.BLEND);
      gl.useProgram(meshProg);
      gl.uniformMatrix4fv(uMesh.viewProj, false, viewProj);
      gl.uniform3f(uMesh.camPos, camX, camY, camZ);
      gl.uniform3f(uMesh.l1Pos, uArr[0], uArr[1], uArr[2]);
      gl.uniform3f(uMesh.l1Col, uArr[3], uArr[4], uArr[5]);
      gl.uniform3f(uMesh.l2Pos, uArr[6], uArr[7], uArr[8]);
      gl.uniform3f(uMesh.l2Col, uArr[9], uArr[10], uArr[11]);
      gl.uniform3f(uMesh.ambient, uArr[12], uArr[13], uArr[14]);
      gl.uniform1f(uMesh.specPow, uArr[15]);
      gl.uniform1f(uMesh.wireMode, 0.0);

      gl.bindVertexArray(meshVao);
      gl.bindBuffer(gl.ARRAY_BUFFER, meshVbo);
      gl.bufferData(gl.ARRAY_BUFFER, verts, gl.DYNAMIC_DRAW);
      gl.bindBuffer(gl.ELEMENT_ARRAY_BUFFER, meshEbo);
      gl.bufferData(gl.ELEMENT_ARRAY_BUFFER, idxs, gl.DYNAMIC_DRAW);
      gl.drawElements(gl.TRIANGLES, idxCount, gl.UNSIGNED_INT, 0);

      // Optional glowing wireframe overlay
      if (wireframe) {
        const lineIdxs = new Uint32Array(idxCount * 2);
        let w = 0;
        for (let i = 0; i < idxCount; i += 3) {
          const a = idxs[i], b = idxs[i + 1], c = idxs[i + 2];
          lineIdxs[w++] = a; lineIdxs[w++] = b;
          lineIdxs[w++] = b; lineIdxs[w++] = c;
          lineIdxs[w++] = c; lineIdxs[w++] = a;
        }
        gl.enable(gl.BLEND);
        gl.blendFunc(gl.SRC_ALPHA, gl.ONE);
        gl.uniform1f(uMesh.wireMode, 1.0);
        gl.bindBuffer(gl.ELEMENT_ARRAY_BUFFER, wireEbo);
        gl.bufferData(gl.ELEMENT_ARRAY_BUFFER, lineIdxs, gl.DYNAMIC_DRAW);
        gl.drawElements(gl.LINES, lineIdxs.length, gl.UNSIGNED_INT, 0);
        gl.bindBuffer(gl.ELEMENT_ARRAY_BUFFER, meshEbo);
      }
    }

    // 3. Glowing additive 3D particles computed in PHP
    if (ptCount > 0) {
      gl.enable(gl.BLEND);
      gl.blendFunc(gl.SRC_ALPHA, gl.ONE);
      gl.depthMask(false);
      gl.useProgram(pointProg);
      gl.uniformMatrix4fv(uPt.viewProj, false, viewProj);
      gl.uniform1f(uPt.pixelRatio, dpr);
      gl.bindVertexArray(ptVao);
      gl.bindBuffer(gl.ARRAY_BUFFER, ptVbo);
      gl.bufferData(gl.ARRAY_BUFFER, pts, gl.DYNAMIC_DRAW);
      gl.drawArrays(gl.POINTS, 0, ptCount);
      gl.depthMask(true);
    }

    gl.bindVertexArray(null);
    return { tris: Math.floor(idxCount / 3), pts: ptCount };
  }

  async function step() {
    if (!active) return;
    rafId = requestAnimationFrame(step);
    if (inFlight) return;
    inFlight = true;

    const now = performance.now();
    const dt = Math.min(0.05, Math.max(0.004, (now - lastWall) / 1000));
    lastWall = now;
    simTime += dt;
    if (autoSpin && !dragging) yaw += dt * 0.38;

    const q = `scene=${encodeURIComponent(scene)}&t=${simTime.toFixed(4)}&dt=${dt.toFixed(4)}&detail=${detail}&morph=${morph.toFixed(2)}&reset=${needsReset ? 1 : 0}`;
    needsReset = false;

    try {
      const res = await host.execScript(scriptPath, q);
      if (res.stderr && errEl) {
        errEl.textContent = res.stderr.trim();
        errEl.style.display = 'block';
      } else if (errEl) {
        errEl.style.display = 'none';
      }
      const { tris, pts } = renderFrame(res.body);

      frameCounter++;
      const win = now - fpsWindowStart;
      if (win >= 350) {
        smoothFps = Math.round((frameCounter * 1000) / win);
        frameCounter = 0;
        fpsWindowStart = now;
      }

      if (statFps) statFps.textContent = `${smoothFps} FPS`;
      if (statPhpMs) statPhpMs.textContent = `${res.elapsed_ms.toFixed(2)} ms`;
      if (statTris) statTris.textContent = `${tris.toLocaleString()} tris · ${pts || 0} pts`;
      if (statBytes) statBytes.textContent = `${(res.body.byteLength / 1024).toFixed(1)} KB/f`;
      drawSparkline(res.elapsed_ms);
    } catch (e) {
      if (errEl) {
        errEl.textContent = String(e.message || e);
        errEl.style.display = 'block';
      }
    } finally {
      inFlight = false;
    }
  }

  // Orbit drag & wheel zoom
  canvas.addEventListener('pointerdown', (e) => {
    dragging = true;
    lastX = e.clientX;
    lastY = e.clientY;
    canvas.setPointerCapture(e.pointerId);
  });
  canvas.addEventListener('pointermove', (e) => {
    if (!dragging) return;
    const dx = e.clientX - lastX;
    const dy = e.clientY - lastY;
    lastX = e.clientX;
    lastY = e.clientY;
    yaw -= dx * 0.008;
    pitch = Math.max(-1.35, Math.min(1.35, pitch + dy * 0.008));
  });
  const endDrag = () => { dragging = false; };
  canvas.addEventListener('pointerup', endDrag);
  canvas.addEventListener('pointercancel', endDrag);
  canvas.addEventListener('wheel', (e) => {
    e.preventDefault();
    distance = Math.max(2.8, Math.min(13.0, distance + e.deltaY * 0.005));
  }, { passive: false });

  // Wire controls
  document.querySelectorAll('[data-gl-scene]').forEach((btn) => {
    btn.addEventListener('click', () => {
      document.querySelectorAll('[data-gl-scene]').forEach((b) => b.classList.remove('active'));
      btn.classList.add('active');
      scene = btn.dataset.glScene;
      if (scene === 'galaxy') needsReset = true;
      if (scene === 'ocean') { pitch = 0.56; distance = 7.6; }
      else if (scene === 'dna') { pitch = 0.14; distance = 6.2; }
      else { pitch = 0.34; distance = 6.4; }
    });
  });

  const detailSel = document.getElementById('gl-detail');
  if (detailSel) detailSel.addEventListener('change', () => { detail = Number(detailSel.value) || 2; });

  const morphRng = document.getElementById('gl-morph');
  if (morphRng) morphRng.addEventListener('input', () => { morph = Number(morphRng.value); });

  const wireChk = document.getElementById('gl-wireframe');
  if (wireChk) wireChk.addEventListener('change', () => { wireframe = wireChk.checked; });

  const spinChk = document.getElementById('gl-autospin');
  if (spinChk) spinChk.addEventListener('change', () => { autoSpin = spinChk.checked; });

  const reloadBtn = document.getElementById('gl-apply-php');
  if (reloadBtn) {
    reloadBtn.addEventListener('click', async () => {
      if (!editorEl) return;
      scriptVersion++;
      scriptPath = `/www/demos/webgl3d_v${scriptVersion}.php`;
      await host.mountFiles({ [scriptPath]: editorEl.value });
      if (scene === 'galaxy') needsReset = true;
      host.toast(`Hot-reloaded ${scriptPath} into ferricphp.wasm OPcache!`);
    });
  }

  const resetBtn = document.getElementById('gl-reset-php');
  if (resetBtn) {
    resetBtn.addEventListener('click', async () => {
      if (!editorEl || !originalSource) return;
      editorEl.value = originalSource;
      scriptVersion++;
      scriptPath = `/www/demos/webgl3d_v${scriptVersion}.php`;
      await host.mountFiles({ [scriptPath]: originalSource });
      needsReset = true;
      host.toast('Reset PHP 3D engine to default');
    });
  }

  return {
    async init() {
      const resp = await fetch('./demos/webgl3d-php.txt');
      originalSource = await resp.text();
      if (editorEl) editorEl.value = originalSource;
      await host.mountFiles({ [scriptPath]: originalSource });
    },
    start() {
      if (active) return;
      active = true;
      lastWall = performance.now();
      fpsWindowStart = lastWall;
      frameCounter = 0;
      rafId = requestAnimationFrame(step);
    },
    stop() {
      active = false;
      if (rafId) cancelAnimationFrame(rafId);
      rafId = 0;
    },
  };
}
