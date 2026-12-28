// Tiny zero-dependency Web Audio retro synthesizer for FerricPHP WASM games.

class RetroAudio {
  constructor() {
    this.ctx = null;
    this.muted = false;
  }

  unlock() {
    if (this.muted) return;
    if (!this.ctx) {
      const AC = window.AudioContext || window.webkitAudioContext;
      if (AC) this.ctx = new AC();
    }
    if (this.ctx && this.ctx.state === 'suspended') {
      this.ctx.resume().catch(() => {});
    }
  }

  setMuted(m) {
    this.muted = !!m;
  }

  tone(freq, endFreq, dur, type = 'square', vol = 0.09, delay = 0) {
    if (this.muted || !this.ctx || this.ctx.state !== 'running') return;
    const t0 = this.ctx.currentTime + delay;
    const osc = this.ctx.createOscillator();
    const gain = this.ctx.createGain();
    osc.type = type;
    osc.frequency.setValueAtTime(freq, t0);
    if (endFreq !== freq) {
      osc.frequency.exponentialRampToValueAtTime(Math.max(20, endFreq), t0 + dur);
    }
    gain.gain.setValueAtTime(vol, t0);
    gain.gain.exponentialRampToValueAtTime(0.0008, t0 + dur);
    osc.connect(gain);
    gain.connect(this.ctx.destination);
    osc.start(t0);
    osc.stop(t0 + dur + 0.01);
  }

  noise(dur, vol = 0.11) {
    if (this.muted || !this.ctx || this.ctx.state !== 'running') return;
    const len = Math.floor(this.ctx.sampleRate * dur);
    const buf = this.ctx.createBuffer(1, len, this.ctx.sampleRate);
    const data = buf.getChannelData(0);
    for (let i = 0; i < len; i++) {
      data[i] = (Math.random() * 2 - 1) * (1 - i / len);
    }
    const src = this.ctx.createBufferSource();
    const filter = this.ctx.createBiquadFilter();
    filter.type = 'lowpass';
    filter.frequency.value = 1100;
    const gain = this.ctx.createGain();
    gain.gain.setValueAtTime(vol, this.ctx.currentTime);
    gain.gain.exponentialRampToValueAtTime(0.001, this.ctx.currentTime + dur);
    src.buffer = buf;
    src.connect(filter);
    filter.connect(gain);
    gain.connect(this.ctx.destination);
    src.start();
  }

  play(name) {
    if (this.muted) return;
    if (!this.ctx || this.ctx.state !== 'running') return;
    switch (name) {
      case 'laser':
        this.tone(880, 210, 0.09, 'square', 0.065);
        break;
      case 'alien_hit':
        this.tone(420, 95, 0.11, 'sawtooth', 0.075);
        this.noise(0.08, 0.07);
        break;
      case 'ufo':
        this.tone(520, 740, 0.09, 'triangle', 0.06);
        this.tone(740, 520, 0.09, 'triangle', 0.06, 0.09);
        break;
      case 'ufo_hit':
        this.tone(920, 140, 0.28, 'sawtooth', 0.09);
        this.noise(0.22, 0.1);
        break;
      case 'march0': this.tone(110, 98, 0.06, 'triangle', 0.06); break;
      case 'march1': this.tone(98, 88, 0.06, 'triangle', 0.06); break;
      case 'march2': this.tone(88, 78, 0.06, 'triangle', 0.06); break;
      case 'march3': this.tone(78, 68, 0.06, 'triangle', 0.06); break;
      case 'player_hit':
        this.tone(180, 42, 0.34, 'sawtooth', 0.11);
        this.noise(0.32, 0.14);
        break;
      case 'jump':
        this.tone(240, 540, 0.11, 'square', 0.06);
        break;
      case 'double_jump':
        this.tone(380, 760, 0.11, 'triangle', 0.07);
        break;
      case 'spring':
        this.tone(200, 880, 0.19, 'sine', 0.09);
        break;
      case 'coin':
        this.tone(740, 740, 0.06, 'square', 0.055);
        this.tone(1108, 1108, 0.12, 'square', 0.055, 0.055);
        break;
      case 'stomp':
        this.tone(280, 520, 0.09, 'sawtooth', 0.075);
        break;
      case 'win':
        this.tone(523, 523, 0.09, 'square', 0.06, 0.0);
        this.tone(659, 659, 0.09, 'square', 0.06, 0.09);
        this.tone(784, 784, 0.09, 'square', 0.06, 0.18);
        this.tone(1046, 1046, 0.22, 'square', 0.07, 0.27);
        break;
      case 'gameover':
        this.tone(330, 310, 0.14, 'sawtooth', 0.07, 0.0);
        this.tone(262, 240, 0.14, 'sawtooth', 0.07, 0.15);
        this.tone(196, 110, 0.32, 'sawtooth', 0.08, 0.30);
        break;
    }
  }
}

export const retroAudio = new RetroAudio();
