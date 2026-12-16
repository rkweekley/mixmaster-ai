/* MixMaster AI — API bridge + shared client state.
   Inside Tauri every call goes through the real command layer; there is no
   simulated data path in this file. */
(function () {
  const hasTauri = !!window.__TAURI__;
  const invoke = hasTauri
    ? (cmd, args) => window.__TAURI__.core.invoke(cmd, args || {})
    : (cmd, args) => {
        if (typeof window.__mmInvoke === 'function') return window.__mmInvoke(cmd, args || {});
        return Promise.reject(new Error('MixMaster backend unavailable (not running inside the app shell).'));
      };

  const MM = {
    S: null,               // latest snapshot
    view: 'overview',
    selectedChannel: 1,
    bank: -1,
    selectedBus: 0,
    live: false,
    prevMode: 'assisted',
    busy: false,
    liveTab: 'overview',
    filter: { historyChannel: '', historyRule: '' },
    toasts: 0,
    timing: { last: 0 },

    call(cmd, args) {
      return invoke(cmd, args || {});
    },

    // Apply a command result that is a full snapshot.
    apply(cmd, args) {
      MM.busy = true;
      return invoke(cmd, args || {})
        .then((snap) => {
          MM.busy = false;
          if (snap && snap.tsMs) MM.S = snap;
          if (window.MM && window.MM.render) window.MM.render();
          return snap;
        })
        .catch((err) => {
          MM.busy = false;
          MM.toast(String(err && err.message ? err.message : err), 'error');
          throw err;
        });
    },

    refresh() {
      return invoke('snapshot').then((snap) => {
        MM.S = snap;
        return snap;
      }).catch((err) => {
        MM.toast(String(err && err.message ? err.message : err), 'error');
      });
    },

    toast(msg, kind) {
      const wrap = document.getElementById('toasts');
      if (!wrap) return;
      const el = document.createElement('div');
      el.className = 'toast ' + (kind || '');
      el.textContent = msg;
      wrap.appendChild(el);
      setTimeout(() => { el.style.opacity = '0'; el.style.transition = 'opacity .25s'; setTimeout(() => el.remove(), 300); }, kind === 'error' ? 6000 : 3500);
    },

    esc(s) {
      return String(s == null ? '' : s)
        .replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;')
        .replace(/"/g, '&quot;').replace(/'/g, '&#39;');
    },

    fmtDb(v, digits) {
      if (v == null || !isFinite(v)) return '-∞';
      return (v > 0 ? '+' : '') + Number(v).toFixed(digits == null ? 1 : digits);
    },
    fmtDbUnit(v, digits) { return MM.fmtDb(v, digits) + ' dB'; },
    fmtHz(v) {
      if (v == null || !isFinite(v)) return '—';
      return v >= 1000 ? (v / 1000).toFixed(v >= 10000 ? 1 : 2) + ' kHz' : Math.round(v) + ' Hz';
    },
    fmtTime(ms) {
      if (!ms) return '—';
      const d = new Date(ms);
      const p = (n) => String(n).padStart(2, '0');
      return p(d.getHours()) + ':' + p(d.getMinutes()) + ':' + p(d.getSeconds());
    },
    fmtDateTime(ms) {
      if (!ms) return '—';
      const d = new Date(ms);
      const p = (n) => String(n).padStart(2, '0');
      return d.getFullYear() + '-' + p(d.getMonth() + 1) + '-' + p(d.getDate()) + ' ' + p(d.getHours()) + ':' + p(d.getMinutes());
    },
    dbPct(db) {
      if (!isFinite(db)) return 0;
      return Math.max(0, Math.min(100, ((db + 60) / 60) * 100));
    },
    levelClass(db) {
      if (db >= -0.5) return 'bad';
      if (db >= -6) return 'warn';
      if (db >= -18) return 'att';
      return '';
    },
    // [wire token, display label] pairs. The wire token is what `set_role` and the
    // snapshot `role` field use (camelCase enum name); the label is for humans.
    ROLES: [
      ['kick', 'Kick'], ['snare', 'Snare'], ['toms', 'Toms'], ['overhead', 'Overheads'],
      ['bass', 'Bass'], ['vocal', 'Lead vocal'], ['backingVocal', 'Backing vocal'], ['speech', 'Speech'],
      ['guitar', 'Guitar'], ['acousticGuitar', 'Acoustic guitar'], ['electricGuitar', 'Electric guitar'],
      ['keys', 'Keys'], ['piano', 'Piano'], ['hat', 'Hi-hat'], ['percussion', 'Percussion'],
      ['playback', 'Playback track'], ['ambient', 'Ambient mic'], ['otherInstrument', 'Other instrument'],
      ['unknown', 'Unknown']
    ],
    roleLabel(role) {
      const row = (this.ROLES || []).find((r) => r[0] === role);
      return row ? row[1] : (role || 'Unknown');
    },
    roleColor(role) {
      return {
        kick: '#8b5cf6', snare: '#ec4899', toms: '#d946ef', overhead: '#0ea5e9',
        bass: '#06b6d4', vocal: '#f59e0b', backingVocal: '#eab308', speech: '#fbbf24',
        guitar: '#84cc16', acousticGuitar: '#65a30d', electricGuitar: '#a3e635',
        keys: '#a78bfa', piano: '#8b5cf6', hat: '#14b8a6', percussion: '#f97316',
        playback: '#38bdf8', ambient: '#94a3b8', otherInstrument: '#64748b', unknown: '#64748b'
      }[role] || '#64748b';
    },
    chColors: ['#ef4444', '#f97316', '#f59e0b', '#84cc16', '#22c55e', '#14b8a6', '#3b82f6', '#a855f7'],
    chColor(c) { return MM.chColors[(c && c.color ? c.color : 0) % MM.chColors.length]; },
    chState(n) { return MM.S && MM.S.console && MM.S.console.channels[n - 1] ? MM.S.console.channels[n - 1] : null; },
    // Signal provenance: levels may come from the renderer's optional audio
    // capture or from console /meters over OSC. Nothing in the UI may require
    // audio capture when OSC meters are flowing.
    captureActive(S) {
      const s = S || MM.S;
      return !!(s && s.capture && s.capture.active);
    },
    meterAnalyses(S) {
      const s = S || MM.S;
      const chans = (s && s.console && s.console.channels) || [];
      return chans.map((c) => c.analysis).filter((a) => a && a.active && (a.levelSource === 'osc-meter' || a.level_source === 'osc-meter'));
    },
    hasLevels(S) {
      return MM.captureActive(S) || MM.meterAnalyses(S).length > 0;
    },
    isMeterAnalysis(a) {
      return !!(a && (a.levelSource === 'osc-meter' || a.level_source === 'osc-meter'));
    },
    // True when the *only* active source is console meters (no audio capture).
    meterOnly(S) {
      return !MM.captureActive(S) && MM.meterAnalyses(S).length > 0;
    },
    paramsChanged() {
      // Used by views to know if any measured level source is available.
      return MM.hasLevels();
    },
    modeLabel(m) {
      return {
        monitorOnly: 'Monitor only', assisted: 'Assisted mixing', autonomous: 'Autonomous mixing',
        soundcheck: 'Soundcheck', livePerformance: 'Live performance', emergencyProtection: 'Emergency protection'
      }[m] || m;
    },
    reasoningPlanState: 'idle',
  };
  window.MM = MM;
})();
