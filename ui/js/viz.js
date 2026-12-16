/* MixMaster AI — canvas visualisations. Everything drawn here is derived from
   measured values in the snapshot (analysis.spectrum, EQ parameters, room
   modes); when there is no measurement the canvas says so instead of drawing
   invented data. */
(function () {
  const V = {};

  function fit(canvas) {
    const dpr = window.devicePixelRatio || 1;
    const r = canvas.getBoundingClientRect();
    const w = Math.max(10, Math.round(r.width));
    const h = Math.max(10, Math.round(canvas.dataset.h ? Number(canvas.dataset.h) : r.height || 140));
    if (canvas.width !== Math.round(w * dpr) || canvas.height !== Math.round(h * dpr)) {
      canvas.width = Math.round(w * dpr);
      canvas.height = Math.round(h * dpr);
    }
    canvas.style.height = h + 'px';
    const ctx = canvas.getContext('2d');
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    return { ctx, w, h };
  }

  function grid(ctx, w, h, pad) {
    ctx.strokeStyle = '#1c2634';
    ctx.lineWidth = 1;
    for (let i = 0; i <= 4; i++) {
      const y = pad.t + (h - pad.t - pad.b) * (i / 4);
      ctx.beginPath(); ctx.moveTo(pad.l, y); ctx.lineTo(w - pad.r, y); ctx.stroke();
    }
    for (let i = 0; i <= 8; i++) {
      const x = pad.l + (w - pad.l - pad.r) * (i / 8);
      ctx.beginPath(); ctx.moveTo(x, pad.t); ctx.lineTo(x, h - pad.b); ctx.stroke();
    }
  }

  V.drawSpectrum = function (canvas, analysis) {
    const { ctx, w, h } = fit(canvas);
    ctx.clearRect(0, 0, w, h);
    const pad = { l: 30, r: 8, t: 10, b: 18 };
    grid(ctx, w, h, pad);
    ctx.fillStyle = '#64708a';
    ctx.font = '9px ui-monospace, monospace';
    ctx.fillText('0 dB', 4, pad.t + 8);
    ctx.fillText('-30', 4, pad.t + (h - pad.t - pad.b) * 0.5 + 3);
    ctx.fillText('-60', 4, h - pad.b - 1);
    const freqs = ['20', '50', '100', '200', '500', '1k', '2k', '5k', '10k'];
    for (let i = 0; i < freqs.length; i++) {
      const x = pad.l + (w - pad.l - pad.r) * (i / (freqs.length - 1));
      ctx.fillText(freqs[i], x - 8, h - 5);
    }
    if (!analysis || !analysis.active || !analysis.spectrum || !analysis.spectrum.length) {
      ctx.fillStyle = '#8d9aae';
      ctx.font = '12px sans-serif';
      ctx.textAlign = 'center';
      ctx.fillText(window.MM && !window.MM.hasLevels(window.MM.S) ? 'No levels yet — no measurements shown' : 'Channel has no signal', w / 2, h / 2);
      ctx.textAlign = 'left';
      return;
    }
    const sp = analysis.spectrum;
    const n = sp.length;
    const x0 = pad.l, y0 = h - pad.b, plotW = w - pad.l - pad.r, plotH = h - pad.t - pad.b;
    const bw = plotW / n;
    for (let i = 0; i < n; i++) {
      const db = isFinite(sp[i]) ? Math.max(-90, Math.min(0, sp[i])) : -90;
      const y = y0 - ((db + 90) / 90) * plotH;
      const g = ctx.createLinearGradient(0, y0, 0, pad.t);
      g.addColorStop(0, '#2b6fff');
      g.addColorStop(0.6, '#5aa7ff');
      g.addColorStop(1, '#a5d8ff');
      ctx.fillStyle = g;
      ctx.fillRect(x0 + i * bw + 0.5, y, Math.max(1, bw - 1), y0 - y);
    }
    // Feedback markers on the spectrum (measured peaks only).
    if (analysis.feedback && analysis.feedback.length) {
      for (const f of analysis.feedback) {
        const x = x0 + plotW * Math.min(1, Math.max(0, (Math.log10(f.freq_hz / 20) / Math.log10(1000))));
        ctx.strokeStyle = 'rgba(248,113,113,' + (0.35 + 0.65 * f.confidence).toFixed(2) + ')';
        ctx.setLineDash([3, 3]);
        ctx.beginPath(); ctx.moveTo(x, pad.t); ctx.lineTo(x, y0); ctx.stroke();
        ctx.setLineDash([]);
        ctx.fillStyle = '#f87171';
        ctx.font = '9px ui-monospace, monospace';
        ctx.fillText(Math.round(f.freq_hz) + ' Hz', Math.min(w - 52, x + 3), pad.t + 9);
      }
    }
  };

  // EQ magnitude estimate for display (sum of band bells). Purely a visual of
  // the parameters currently on the channel, not a claim of measured response.
  function eqGainAt(channel, f) {
    let g = 0;
    const bands = (channel && channel.eq) || [];
    bands.forEach((b, i) => {
      if (i === 0 && b.type === 0) return; // LCut handled separately
      if (i === bands.length - 1 && b.type === 5) return;
      const oct = Math.log2(f / Math.max(20, b.freq));
      const width = Math.max(0.12, 1.2 / Math.max(0.3, b.q || 1));
      if (i === 1) g += b.gain / (1 + Math.exp((oct + 0.45) * 8)); // low shelf
      else if (i === 2) g += b.gain * Math.exp(-0.5 * Math.pow(oct / width, 2)); // peaking
      else if (i === 3) g += b.gain * Math.exp(-0.5 * Math.pow(oct / (width * 1.3), 2)); // peaking
      else g += b.gain / (1 + Math.exp((-(oct - 0.45)) * 8)); // high shelf
    });
    return g;
  }

  const EQ_MIN_DB = -15, EQ_MAX_DB = 15;
  const EQ_FMIN = 20, EQ_FMAX = 20000;

  V.drawEq = function (canvas, channel, selectedBand) {
    const { ctx, w, h } = fit(canvas);
    ctx.clearRect(0, 0, w, h);
    const pad = { l: 34, r: 12, t: 12, b: 20 };
    const plot = { x: pad.l, y: pad.t, w: w - pad.l - pad.r, h: h - pad.t - pad.b };
    ctx.strokeStyle = '#1c2634';
    for (let db = -12; db <= 12; db += 6) {
      const y = plot.y + plot.h * (1 - (db - EQ_MIN_DB) / (EQ_MAX_DB - EQ_MIN_DB));
      ctx.beginPath(); ctx.moveTo(plot.x, y); ctx.lineTo(plot.x + plot.w, y); ctx.stroke();
      ctx.fillStyle = '#64708a'; ctx.font = '9px ui-monospace, monospace';
      ctx.fillText((db > 0 ? '+' : '') + db, 4, y + 3);
    }
    [20, 50, 100, 200, 500, 1000, 2000, 5000, 10000, 20000].forEach((f) => {
      const x = plot.x + plot.w * (Math.log10(f / EQ_FMIN) / Math.log10(EQ_FMAX / EQ_FMIN));
      ctx.strokeStyle = (f === 100 || f === 1000 || f === 10000) ? '#253246' : '#1c2634';
      ctx.beginPath(); ctx.moveTo(x, plot.y); ctx.lineTo(x, plot.y + plot.h); ctx.stroke();
      if (f === 100 || f === 1000 || f === 10000) {
        ctx.fillStyle = '#64708a'; ctx.font = '9px ui-monospace, monospace';
        ctx.fillText(f >= 1000 ? f / 1000 + 'k' : String(f), x - 9, h - 5);
      }
    });
    // 0 dB line
    const y0 = plot.y + plot.h * (1 - (0 - EQ_MIN_DB) / (EQ_MAX_DB - EQ_MIN_DB));
    ctx.strokeStyle = '#334155'; ctx.beginPath(); ctx.moveTo(plot.x, y0); ctx.lineTo(plot.x + plot.w, y0); ctx.stroke();
    if (!channel) return;
    // Response curve
    ctx.beginPath();
    for (let i = 0; i <= 240; i++) {
      const t = i / 240;
      const f = EQ_FMIN * Math.pow(EQ_FMAX / EQ_FMIN, t);
      const g = Math.max(EQ_MIN_DB, Math.min(EQ_MAX_DB, eqGainAt(channel, f)));
      const x = plot.x + plot.w * t;
      const y = plot.y + plot.h * (1 - (g - EQ_MIN_DB) / (EQ_MAX_DB - EQ_MIN_DB));
      if (i === 0) ctx.moveTo(x, y); else ctx.lineTo(x, y);
    }
    ctx.strokeStyle = '#5aa7ff'; ctx.lineWidth = 2; ctx.stroke();
    ctx.lineWidth = 1;
    // Band handles
    const pts = [];
    (channel.eq || []).forEach((b, i) => {
      if (i === 0 && b.type === 0) return;
      if (i === (channel.eq.length - 1) && b.type === 5) return;
      const tx = Math.log10(Math.max(EQ_FMIN, Math.min(EQ_FMAX, b.freq)) / EQ_FMIN) / Math.log10(EQ_FMAX / EQ_FMIN);
      const x = plot.x + plot.w * tx;
      const y = plot.y + plot.h * (1 - (Math.max(EQ_MIN_DB, Math.min(EQ_MAX_DB, b.gain)) - EQ_MIN_DB) / (EQ_MAX_DB - EQ_MIN_DB));
      pts.push({ band: i, x, y, freq: b.freq, gain: b.gain, q: b.q });
      ctx.beginPath();
      ctx.arc(x, y, i === selectedBand ? 7 : 5, 0, Math.PI * 2);
      ctx.fillStyle = i === selectedBand ? '#ffffff' : '#5aa7ff';
      ctx.fill();
      ctx.strokeStyle = '#0b1017'; ctx.stroke();
      ctx.fillStyle = '#cfe1ff'; ctx.font = '10px ui-monospace, monospace';
      ctx.fillText('B' + (i + 1), x + 8, y - 6);
    });
    canvas._mmEq = { plot, pts };
  };

  // Convert a pointer event on an EQ canvas into {band, freq, gain}.
  V.eqHit = function (canvas, ev) {
    const geom = canvas._mmEq;
    if (!geom) return null;
    const r = canvas.getBoundingClientRect();
    const x = ev.clientX - r.left, y = ev.clientY - r.top;
    let best = null, bestD = 22;
    for (const p of geom.pts) {
      const d = Math.hypot(p.x - x, p.y - y);
      if (d < bestD) { bestD = d; best = p; }
    }
    if (!best) return null;
    const t = Math.max(0, Math.min(1, (x - geom.plot.x) / geom.plot.w));
    const freq = Math.round(EQ_FMIN * Math.pow(EQ_FMAX / EQ_FMIN, t));
    const g = 1 - Math.max(0, Math.min(1, (y - geom.plot.y) / geom.plot.h));
    const gain = Math.round((EQ_MIN_DB + g * (EQ_MAX_DB - EQ_MIN_DB)) * 10) / 10;
    return { band: best.band, freq, gain };
  };

  V.drawRoomModes = function (canvas, modes, maxHz, schroederHz) {
    const { ctx, w, h } = fit(canvas);
    ctx.clearRect(0, 0, w, h);
    if (!modes || !modes.length) {
      ctx.fillStyle = '#8d9aae'; ctx.font = '12px sans-serif'; ctx.textAlign = 'center';
      ctx.fillText('Run the room diagnosis to see room modes', w / 2, h / 2);
      ctx.textAlign = 'left';
      return;
    }
    const pad = { l: 34, r: 12, t: 12, b: 22 };
    const plot = { x: pad.l, y: pad.t, w: w - pad.l - pad.r, h: h - pad.t - pad.b };
    const fmin = 20, fmax = maxHz || 200;
    const fx = (f) => plot.x + plot.w * (Math.log10(f / fmin) / Math.log10(fmax / fmin));
    ctx.strokeStyle = '#1c2634';
    [20, 30, 40, 50, 75, 100, 150, 200].filter((f) => f <= fmax).forEach((f) => {
      const x = fx(f);
      ctx.beginPath(); ctx.moveTo(x, plot.y); ctx.lineTo(x, plot.y + plot.h); ctx.stroke();
      ctx.fillStyle = '#64708a'; ctx.font = '9px ui-monospace, monospace';
      ctx.fillText(String(f), x - 7, h - 5);
    });
    ctx.fillStyle = '#64708a'; ctx.fillText('Hz', 4, plot.y + 8);
    const kinds = { axial: '#f87171', tangential: '#fb923c', oblique: '#5aa7ff' };
    const heights = { axial: 0.92, tangential: 0.6, oblique: 0.34 };
    modes.forEach((m) => {
      if (m.frequencyHz > fmax) return;
      const kind = String(m.kind || 'axial').toLowerCase();
      const x = fx(m.frequencyHz);
      const hh = plot.h * (heights[kind] || 0.4) * Math.max(0.45, Math.min(1, m.weight || 1));
      ctx.fillStyle = kinds[kind] || '#5aa7ff';
      ctx.globalAlpha = 0.78;
      ctx.fillRect(x - 1.5, plot.y + plot.h - hh, 3, hh);
      ctx.globalAlpha = 1;
    });
    if (schroederHz && schroederHz <= fmax) {
      const x = fx(schroederHz);
      ctx.strokeStyle = '#f4d35e'; ctx.setLineDash([5, 4]);
      ctx.beginPath(); ctx.moveTo(x, plot.y); ctx.lineTo(x, plot.y + plot.h); ctx.stroke();
      ctx.setLineDash([]);
      ctx.fillStyle = '#f4d35e'; ctx.font = '10px ui-monospace, monospace';
      ctx.fillText('Schroeder ' + Math.round(schroederHz) + ' Hz', Math.min(x + 4, w - 120), plot.y + 10);
    }
    // Legend
    let lx = plot.x + 4;
    ['axial', 'tangential', 'oblique'].forEach((k) => {
      ctx.fillStyle = kinds[k]; ctx.fillRect(lx, plot.y + plot.h - 8, 8, 8);
      ctx.fillStyle = '#8d9aae'; ctx.font = '9px sans-serif';
      ctx.fillText(k, lx + 11, plot.y + plot.h - 1);
      lx += 66;
    });
  };

  V.drawBars = function (canvas, values, opts) {
    // Generic bar chart: values [{label, value, color}]
    const { ctx, w, h } = fit(canvas);
    ctx.clearRect(0, 0, w, h);
    if (!values || !values.length) return;
    const max = opts && opts.max != null ? opts.max : Math.max.apply(null, values.map((v) => v.value).concat([1]));
    const pad = { l: 8, r: 8, t: 8, b: 20 };
    const bw = (w - pad.l - pad.r) / values.length;
    values.forEach((v, i) => {
      const bh = Math.max(1, (Math.max(0, v.value) / max) * (h - pad.t - pad.b));
      ctx.fillStyle = v.color || '#5aa7ff';
      ctx.fillRect(pad.l + i * bw + 2, h - pad.b - bh, Math.max(2, bw - 4), bh);
      ctx.fillStyle = '#8d9aae'; ctx.font = '9px ui-monospace, monospace';
      ctx.fillText(v.label, pad.l + i * bw + 3, h - 6);
    });
  };

  window.Viz = V;
})();
