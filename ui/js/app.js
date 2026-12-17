/* MixMaster AI — application shell: routing, polling, action dispatch, live
   performance overlay, keyboard shortcuts. */
(function () {
  const MM = window.MM;
  const h = MM.esc;

  const NAV = [
    { id: 'overview', n: 1, ico: '◉', label: 'Overview' },
    { id: 'mixer', n: 2, ico: '🎚', label: 'Mixer' },
    { id: 'channels', n: 3, ico: '≡', label: 'Channels' },
    { id: 'buses', n: 4, ico: '⇥', label: 'Buses' },
    { id: 'effects', n: 5, ico: '✦', label: 'Effects' },
    { id: 'ai', n: 6, ico: '⚡', label: 'AI Engineer' },
    { id: 'room', n: 7, ico: '◫', label: 'Room Tuning' },
    { id: 'scenes', n: 8, ico: '⛁', label: 'Scenes & Profiles' },
    { id: 'history', n: 9, ico: '↺', label: 'History' },
    { id: 'settings', n: 10, ico: '⚙', label: 'Settings' },
  ];

  MM.renderTop = function () {
    const S = MM.S;
    const el = document.getElementById('topbar');
    if (!el) return;
    if (!S) {
      el.innerHTML = `<div class="brand"><span class="mark">M</span><span>MixMaster AI<small>AUTONOMOUS LIVE SOUND</small></span></div><span class="spacer"></span><span class="pill"><span class="dot"></span>Connecting…</span>`;
      return;
    }
    const link = S.link, cap = S.capture;
    const recs = (S.recommendations || []).length;
    el.innerHTML = `
      <div class="brand"><span class="mark">M</span><span>MixMaster AI<small>AUTONOMOUS LIVE SOUND</small></span></div>
      <span class="pill ${link.connected ? 'ok' : 'bad'}" title="${link.connected ? (S.sim ? 'Simulator link' : link.host + ':' + link.port) : 'No console link'}"><span class="dot"></span>${link.connected ? (S.sim ? 'Simulator' : h(link.host)) : 'No console'}</span>
      ${S.sim ? '<span class="pill sim" title="Console state comes from the test simulator, not a physical X32"><span class="dot"></span>SIMULATED CONSOLE</span>' : ''}
      ${(() => {
        const meterOnly = MM.meterOnly(S);
        const meterN = MM.meterAnalyses(S).length;
        const capLive = cap && cap.active;
        const cls = capLive ? (cap.health && cap.health.receiving ? 'ok' : 'warn') : (meterOnly ? 'ok' : '');
        const label = capLive ? ((cap.health && cap.health.receiving) ? 'Audio live' : 'Waiting for audio') : (meterOnly ? 'OSC meters · ' + meterN + ' ch' : 'No levels');
        const title = capLive ? 'Audio capture running' : (meterOnly ? 'Levels from console OSC /meters — no audio capture or USB card needed' : 'No signal source yet');
        return `<span class="pill ${cls}" title="${title}"><span class="dot"></span>${label}</span>`;
      })()}
      <span class="spacer"></span>
      <label class="inline">Mode
        <select id="mode-select" ${link.connected ? '' : 'disabled'}>
          ${['monitorOnly', 'assisted', 'autonomous', 'soundcheck', 'livePerformance', 'emergencyProtection'].map((m) => `<option value="${m}" ${S.mode === m ? 'selected' : ''}>${h(MM.modeLabel(m))}</option>`).join('')}
        </select>
      </label>
      <button class="btn ${MM.live ? 'live on' : 'live'}" data-act="live-toggle">${MM.live ? 'Exit LIVE' : 'LIVE'}</button>
      <button class="btn small" data-act="cycle" title="Run one observe → decide → apply → verify cycle" ${link.connected ? '' : 'disabled'}>Run cycle</button>
      <button class="btn small" data-act="undo" title="Undo the last active AI adjustment" ${link.connected ? '' : 'disabled'}>Undo</button>
      ${recs ? `<span class="pill ai" title="Open recommendations"><span class="dot" style="background:var(--blue)"></span>${recs} proposal${recs === 1 ? '' : 's'}</span>` : ''}
    `;
  };

  MM.renderNav = function () {
    const S = MM.S;
    const el = document.getElementById('nav');
    if (!el) return;
    const recs = S ? (S.recommendations || []).length : 0;
    let html = '';
    for (const n of NAV) {
      let badge = '';
      if (n.id === 'ai' && recs) badge = `<span class="badge ai">${recs}</span>`;
      if (n.id === 'room' && S && S.room && S.room.view && S.room.view.diagnosis.issues.some((i) => String(i.severity).toLowerCase() === 'critical')) badge = '<span class="badge hot">!</span>';
      html += `<button class="${MM.view === n.id ? 'active' : ''}" data-act="goto" data-view="${n.id}"><span class="num">${n.n}</span><span class="ico">${n.ico}</span><span>${h(n.label)}</span>${badge}</button>`;
    }
    html += `<div class="nav-footer">
      ${S ? `<div class="mono" style="font-size:10px">cycle ${S.settings.cycleCount} · ${S.settings.lastCycleMs ? MM.fmtTime(S.settings.lastCycleMs) : '—'}</div>` : ''}
      <div style="margin-top:4px">MixMaster AI v0.1.4<br>Measure · diagnose · propose · verify</div>
    </div>`;
    el.innerHTML = html;
  };

  function drawViewCanvases() {
    const S = MM.S;
    if (!S) return;
    if (!MM.live && MM.view === 'channels') {
      const entry = MM.chState(MM.selectedChannel || 1);
      const spec = document.getElementById('ch-spectrum');
      if (spec) window.Viz.drawSpectrum(spec, entry ? entry.analysis : null);
      const eq = document.getElementById('ch-eq');
      if (eq && entry) {
        window.Viz.drawEq(eq, entry.state, MM.selectedBand);
        if (!eq._mmBound) {
          eq._mmBound = true;
          bindEqDrag(eq);
        }
      }
    }
    if (!MM.live && MM.view === 'room') {
      const c = document.getElementById('room-modes');
      if (c && S.room.view) {
        window.Viz.drawRoomModes(c, S.room.view.modes, Math.min(S.room.view.diagnosis.schroederHz, 300), S.room.view.diagnosis.schroederHz);
      }
    }
  }

  function bindEqDrag(canvas) {
    let dragging = null;
    canvas.addEventListener('pointerdown', (ev) => {
      const hit = window.Viz.eqHit(canvas, ev);
      if (!hit) return;
      dragging = hit;
      MM.selectedBand = hit.band;
      canvas.setPointerCapture(ev.pointerId);
      MM.dragging = true;
    });
    canvas.addEventListener('pointermove', (ev) => {
      if (!dragging) return;
      const hit = window.Viz.eqHit(canvas, ev);
      if (!hit) return;
      dragging = { band: hit.band, freq: hit.freq, gain: hit.gain };
      const entry = MM.chState(MM.selectedChannel || 1);
      if (entry) {
        const temp = { eq: entry.state.eq.map((b) => Object.assign({}, b)) };
        temp.eq[dragging.band].freq = dragging.freq;
        temp.eq[dragging.band].gain = dragging.gain;
        window.Viz.drawEq(canvas, temp, MM.selectedBand);
      }
    });
    const endDrag = (ev) => {
      if (!dragging) return;
      const d = dragging;
      dragging = null;
      MM.dragging = false;
      const ch = MM.selectedChannel || 1;
      MM.apply('apply_param', { param: { kind: 'eqFreq', channel: ch, band: d.band }, value: d.freq })
        .then(() => MM.apply('apply_param', { param: { kind: 'eqGain', channel: ch, band: d.band }, value: d.gain }))
        .catch(() => {});
    };
    canvas.addEventListener('pointerup', endDrag);
    canvas.addEventListener('pointercancel', () => { dragging = null; MM.dragging = false; });
  }

  MM.render = function () {
    if (!MM.S) {
      MM.renderTop();
      const main = document.getElementById('main');
      if (main && !MM.bootError) main.innerHTML = `<div class="empty">Connecting to the MixMaster backend…</div>`;
      if (MM.live) { const lr = document.getElementById('live-root'); if (lr) lr.innerHTML = ''; }
      return;
    }
    MM.renderTop();
    MM.renderNav();
    const lr = document.getElementById('live-root');
    if (MM.live) {
      lr.innerHTML = window.Views.liveOverlay();
      return;
    }
    if (lr.innerHTML) lr.innerHTML = '';
    const fn = window.Views[MM.view] || window.Views.overview;
    const main = document.getElementById('main');
    const scroll = main.scrollTop;
    try {
      main.innerHTML = fn();
    } catch (err) {
      main.innerHTML = `<div class="empty"><b>View error.</b><br>${h(String(err && err.stack ? err.stack : err))}</div>`;
    }
    main.scrollTop = scroll;
    drawViewCanvases();
  };

  // ---- Draft helpers -------------------------------------------------------
  function setPath(obj, path, value) {
    const parts = path.split('.');
    let o = obj;
    for (let i = 0; i < parts.length - 1; i++) {
      const k = Number.isFinite(Number(parts[i])) && Array.isArray(o) ? Number(parts[i]) : parts[i];
      if (o[k] == null) o[k] = {};
      o = o[k];
    }
    const lastKey = parts[parts.length - 1];
    const k = Array.isArray(o) && Number.isFinite(Number(lastKey)) ? Number(lastKey) : lastKey;
    o[k] = value;
  }

  function num(el) {
    const v = Number(el.value);
    return Number.isFinite(v) ? v : null;
  }

  // ---- Action dispatch -----------------------------------------------------
  MM.act = function (name, el, ev) {
    const d = el.dataset || {};
    const S = MM.S;
    switch (name) {
      case 'goto':
        MM.view = d.view; MM.selectedChannel = MM.selectedChannel || 1; MM.render(); break;
      case 'goto-channel':
        MM.selectedChannel = Number(d.ch); MM.view = 'channels'; MM.live = false; MM.render(); break;
      case 'cycle':
        MM.apply('cycle_now').then(() => MM.toast('Cycle complete', 'ok')).catch(() => {}); break;
      case 'undo':
        MM.apply('undo_last').then(() => MM.toast('Last AI adjustment undone', 'ok')).catch(() => {}); break;
      case 'live-toggle':
        MM.live = !MM.live;
        if (MM.live) MM.prevMode = S && S.mode ? S.mode : 'assisted';
        MM.render(); break;
      case 'emergency-stop':
        if (S.mode !== 'emergencyProtection') MM.prevMode = S.mode;
        MM.apply('set_mode', { mode: 'emergencyProtection' }).then(() => MM.toast('Emergency protection engaged', 'ok')).catch(() => {}); break;
      case 'live-resume':
        MM.apply('set_mode', { mode: MM.prevMode || 'assisted' }).catch(() => {}); break;

      case 'bank': MM.bank = Number(d.bank); MM.render(); break;
      case 'select-channel': MM.selectedChannel = Number(d.ch); MM.render(); break;
      case 'mute': {
        const entry = MM.chState(Number(d.ch));
        if (entry) MM.apply('set_channel_mute', { channel: Number(d.ch), muted: !entry.state.muted }).catch(() => {});
        break;
      }
      case 'rename-channel': {
        const div = el;
        if (div.querySelector('input')) break;
        const ch = MM.chState(Number(d.ch));
        if (!ch) break;
        const old = ch.state.name;
        MM.editing = true;
        const inp = document.createElement('input');
        inp.value = old;
        div.textContent = '';
        div.appendChild(inp);
        inp.focus(); inp.select();
        let done = false;
        const finish = (commit) => {
          if (done) return; done = true;
          MM.editing = false;
          const val = inp.value.trim();
          if (commit && val && val !== old) {
            MM.apply('set_channel_name', { channel: Number(d.ch), name: val }).catch(() => {});
          } else {
            div.textContent = old;
          }
        };
        inp.addEventListener('keydown', (e) => { if (e.key === 'Enter') finish(true); if (e.key === 'Escape') finish(false); e.stopPropagation(); });
        inp.addEventListener('blur', () => finish(true));
        break;
      }
      case 'rec-apply': MM.apply('apply_recommendation', { id: d.id }).then(() => MM.toast('Adjustment applied and journaled', 'ok')).catch(() => {}); break;
      case 'rec-reject': MM.apply('reject_recommendation', { id: d.id }).catch(() => {}); break;
      case 'clear-rejections': MM.apply('clear_rejections').catch(() => {}); break;
      case 'run-reasoning': {
        MM.busy = true;
        MM.toast(S.reasoning.enabled ? 'Asking the reasoning layer…' : 'Reasoning layer disabled — deterministic ranking');
        MM.call('run_reasoning').then((snap) => {
          MM.busy = false; if (snap && snap.tsMs) MM.S = snap; MM.render();
        }).catch((e) => { MM.busy = false; MM.toast(String(e && e.message ? e.message : e), 'error'); });
        break;
      }
      case 'local-plan':
        MM.call('reasoning_local_plan').then((snap) => { if (snap && snap.tsMs) MM.S = snap; MM.render(); }).catch((e) => MM.toast(String(e && e.message ? e.message : e), 'error')); break;

      case 'eq-store-a': case 'eq-store-b': {
        const entry = MM.chState(MM.selectedChannel || 1);
        if (!entry) break;
        const snap = { hpfHz: entry.state.hpf_hz, eq: entry.state.eq.map((b) => ({ freq: b.freq, gain: b.gain, q: b.q })) };
        MM.ab = MM.ab || {};
        MM.ab[name === 'eq-store-a' ? 'A' : 'B'] = snap;
        MM.abStatus = `${MM.ab.A ? 'A ✓' : 'A —'} · ${MM.ab.B ? 'B ✓' : 'B —'}`;
        MM.render(); break;
      }
      case 'eq-switch-ab': {
        const entry = MM.chState(MM.selectedChannel || 1);
        if (!entry) break;
        const store = MM.ab || {};
        if (MM.abActive === 'A' && store.B) { MM.abActive = 'B'; applyEqSnapshot(Number(d.ch || MM.selectedChannel), store.B); }
        else if (store.A) { MM.abActive = 'A'; applyEqSnapshot(Number(d.ch || MM.selectedChannel), store.A); }
        else MM.toast('Store A first', 'error');
        break;
      }

      // Room tuning
      case 'room-add-speaker':
        MM._roomDraft().speakers.push({ name: 'Speaker ' + (MM._roomDraft().speakers.length + 1), xM: 2, yM: 1, zM: 2.4, aimDeg: 0, coverageAngleDeg: 90 }); MM.render(); break;
      case 'room-add-sub':
        MM._roomDraft().subwoofers.push({ name: 'Sub ' + (MM._roomDraft().subwoofers.length + 1), xM: 7, yM: 1, zM: 0.5, maxSpl1m: null }); MM.render(); break;
      case 'room-remove-speaker': MM._roomDraft().speakers.splice(Number(d.i), 1); MM.render(); break;
      case 'room-remove-sub': MM._roomDraft().subwoofers.splice(Number(d.i), 1); MM.render(); break;
      case 'room-parse-rt60': {
        const text = (MM.roomImports && MM.roomImports.rt60) || '';
        MM.call('room_import_rt60', { text }).then((vals) => {
          MM.roomImports.rt60Parsed = vals;
          MM.toast(`Parsed ${vals.length} RT60 band value(s)`, 'ok'); MM.render();
        }).catch((e) => MM.toast('RT60 import: ' + String(e && e.message ? e.message : e), 'error')); break;
      }
      case 'room-parse-response': {
        const text = (MM.roomImports && MM.roomImports.response) || '';
        MM.call('room_import_response', { text }).then((pts) => {
          MM.roomImports.responseParsed = pts;
          MM.toast(`Parsed ${pts.length} frequency-response point(s)`, 'ok'); MM.render();
        }).catch((e) => MM.toast('Response import: ' + String(e && e.message ? e.message : e), 'error')); break;
      }
      case 'room-use-measurement': {
        const imp = MM.roomImports || {};
        if (!imp.rt60Parsed || !imp.rt60Parsed.length) { MM.toast('Parse RT60 values first', 'error'); break; }
        MM.roomUseMeasurement = { rt60BandsS: imp.rt60Parsed, frequencyResponse: imp.responseParsed || [], source: 'rew_import' };
        MM.toast('Parsed measurement will be used in the next diagnosis', 'ok'); break;
      }
      case 'room-clear-measurement':
        MM.roomUseMeasurement = null; MM.roomImports.rt60Parsed = []; MM.roomImports.responseParsed = []; MM.toast('Measurement cleared — Sabine estimate only', 'ok'); MM.runRoomDiagnosis(); break;
      case 'room-run': MM.runRoomDiagnosis(); break;
      case 'room-save-venue': {
        const name = (MM.roomSaveName || '').trim();
        if (!name) { MM.toast('Enter a venue name first', 'error'); break; }
        MM.apply('save_venue', { name, notes: MM.roomSaveNotes || '' }).then(() => { MM.toast('Venue saved', 'ok'); }).catch(() => {});
        break;
      }
      case 'room-load-venue':
        MM.apply('load_venue', { name: d.name }).then((snap) => {
          MM.roomDraft = null; MM.roomImports = null; MM.roomUseMeasurement = undefined;
          MM.toast(`Loaded venue "${d.name}"`, 'ok');
        }).catch(() => {}); break;
      case 'room-delete-venue':
        if (window.confirm(`Delete venue "${d.name}"?`)) MM.apply('delete_venue', { name: d.name }).catch(() => {}); break;

      // Scenes & profiles
      case 'save-scene': {
        const name = (MM.sceneName || '').trim();
        if (!name) { MM.toast('Enter a snapshot name', 'error'); break; }
        MM.apply('save_scene', { name }).then(() => { MM.sceneName = ''; MM.render(); MM.toast('Snapshot saved', 'ok'); }).catch(() => {});
        break;
      }
      case 'delete-scene':
        if (window.confirm('Delete this snapshot?')) MM.apply('delete_scene', { id: Number(d.id) }).catch(() => {}); break;
      case 'restore-scene':
        if (!window.confirm('Restore this snapshot to the console? Only faders, master, HPF, EQ, compressor threshold/ratio and active send levels are written, and each value passes the safety range check.')) break;
        MM.apply('restore_scene', { id: Number(d.id) }).then((snap) => {
          const r = snap && snap.restoreResult;
          if (r) MM.toast(`Restore: ${r.applied} written, ${r.unchanged} already matching, ${r.denied} denied by safety`, r.denied ? 'error' : 'ok');
          MM.render();
        }).catch(() => {}); break;
      case 'capture-singer': {
        const sd = MM.singerDraft || {};
        if (!sd.name || !sd.name.trim()) { MM.toast('Profile name is required', 'error'); break; }
        MM.call('capture_singer_profile', { name: sd.name.trim(), role: sd.role || '', sourceChannel: Number(sd.sourceChannel), includePreamp: !!sd.includePreamp, includeMix: !!sd.includeMix })
          .then((res) => { MM.singerDraft = null; MM.refresh().then(() => MM.render()); MM.toast(`Captured ${res.entries} settings from channel ${sd.sourceChannel}`, 'ok'); })
          .catch((e) => MM.toast(String(e && e.message ? e.message : e), 'error'));
        break;
      }
      case 'delete-singer':
        if (window.confirm('Delete this singer profile?')) MM.call('delete_singer_profile', { id: Number(d.id) }).then(() => MM.refresh().then(() => MM.render())).catch((e) => MM.toast(String(e && e.message ? e.message : e), 'error'));
        break;
      case 'apply-singer': {
        const sd = MM.singerDraft || {};
        const target = Number(sd.target);
        MM.call('preview_singer_profile', { id: Number(d.id), target, includePreamp: !!sd.includePreamp, includeMix: !!sd.includeMix })
          .then((pv) => {
            const lines = (pv.writes || []).slice(0, 40).join('\n');
            const more = (pv.writes || []).length > 40 ? `\n…and ${pv.writes.length - 40} more` : '';
            const msg = `Apply "${pv.profileName}" to channel ${String(target).padStart(2, '0')} (${pv.targetName || 'unnamed'})?\n\n` +
              `${pv.writeCount} writes. Channel ${String(target).padStart(2, '0')} will be muted during the write, every value read back, and left muted if anything fails.\n` +
              `Does not change phantom power, input source, name or colour.\n\nAddresses:\n${lines}${more}`;
            if (!window.confirm(msg)) return;
            MM.call('apply_singer_profile', { id: Number(d.id), target, includePreamp: !!sd.includePreamp, includeMix: !!sd.includeMix, confirmed: true })
              .then(() => { MM.refresh().then(() => MM.render()); MM.toast(`Applied "${pv.profileName}" to channel ${target}`, 'ok'); })
              .catch((e) => MM.toast(String(e && e.message ? e.message : e), 'error'));
          })
          .catch((e) => MM.toast(String(e && e.message ? e.message : e), 'error'));
        break;
      }
      case 'undo-singer': {
        const ch = Number(d.ch);
        if (!window.confirm(`Undo the last singer profile applied to channel ${String(ch).padStart(2, '0')}? The channel will be muted during the restore and left muted if anything fails.`)) break;
        MM.call('undo_singer_profile', { target: ch, confirmed: true })
          .then(() => { MM.refresh().then(() => MM.render()); MM.toast(`Channel ${ch} restored`, 'ok'); })
          .catch((e) => MM.toast(String(e && e.message ? e.message : e), 'error'));
        break;
      }
      case 'save-profile': {
        const pd = MM.profileDraft;
        if (!pd.name || !pd.name.trim()) { MM.toast('Profile name is required', 'error'); break; }
        let processing;
        try { processing = JSON.parse(pd.processing || '{}'); } catch (e) { MM.toast('Processing notes must be valid JSON: ' + e.message, 'error'); break; }
        MM.apply('save_channel_profile', { profile: { channel: Number(pd.channel), name: pd.name.trim(), role: pd.role, processing, locked: !!pd.locked, updatedMs: 0 } })
          .then(() => { MM.profileDraft = null; MM.render(); MM.toast('Profile saved', 'ok'); }).catch(() => {});
        break;
      }
      case 'edit-profile': {
        const p = (MM.S.profiles || []).find((x) => x.channel === Number(d.ch));
        if (p) { MM.profileDraft = { channel: p.channel, name: p.name, role: p.role, processing: JSON.stringify(p.processing, null, 2), locked: !!p.locked }; MM.render(); }
        break;
      }
      case 'delete-profile':
        MM.apply('delete_channel_profile', { channel: Number(d.ch) }).catch(() => {}); break;
      case 'export-history': MM.exportHistory(); break;

      // Settings
      case 'connect': {
        const c = MM.connDraft || { host: '127.0.0.1', port: 10023, sim: false };
        MM.apply('connect', { host: c.host, port: Number(c.port) || 10023, sim: !!c.sim })
          .then(() => MM.toast(c.sim ? 'Connected to simulator' : 'Connected to console', 'ok')).catch(() => {});
        break;
      }
      case 'disconnect': MM.apply('disconnect').catch(() => {}); break;
      case 'list-devices':
        MM.call('list_capture_devices').then((devs) => { MM.captureDevices = devs; MM.deviceError = null; MM.render(); })
          .catch((e) => { MM.captureDevices = []; MM.deviceError = String(e && e.message ? e.message : e); MM.render(); });
        break;
      case 'start-capture': {
        const cap = MM.captureDraft;
        let mainLr = null;
        if (cap.useMainLr) {
          if (!Number.isFinite(Number(cap.lrL)) || !Number.isFinite(Number(cap.lrR))) { MM.toast('Enter Main L/R device channels', 'error'); break; }
          mainLr = [Number(cap.lrL), Number(cap.lrR)];
        }
        MM.apply('start_capture', { device: cap.device || null, channels: Number(cap.channels) || 16, mainLr })
          .then(() => MM.toast('Audio capture started', 'ok')).catch(() => {});
        break;
      }
      case 'stop-capture': MM.apply('stop_capture').then(() => MM.toast('Capture stopped', 'ok')).catch(() => {}); break;
      case 'save-reasoning': {
        const r = MM.reasonDraft;
        const cfg = { enabled: !!r.enabled, endpoint: r.endpoint, model: r.model, apiKeyEnv: r.apiKeyEnv, timeoutS: Number(r.timeoutS), jsonMode: !!r.jsonMode, maxPriorities: Number(r.maxPriorities), temperature: Number(r.temperature) };
        MM.apply('set_reasoning_config', { config: cfg }).then(() => { MM.reasonDraft = null; MM.render(); MM.toast('Reasoning config saved', 'ok'); }).catch(() => {});
        break;
      }
      case 'backup':
        MM.apply('backup_to', { path: MM.backupPath }).then(() => MM.toast('Backup written to ' + MM.backupPath, 'ok')).catch(() => {}); break;
      case 'save-settings': {
        const stored = Object.assign({}, (MM.S.settings.stored || {}), { operatorNotes: MM.operatorNotes || '' });
        MM.apply('save_settings', { settings: stored }).then(() => MM.toast('Settings saved', 'ok')).catch(() => {});
        break;
      }
      case 'toggle-manual-override':
        MM.manualOverride = !MM.manualOverride; MM.render(); break;
      default:
        break;
    }
  };

  function applyEqSnapshot(channel, snap) {
    if (!snap) return;
    MM.apply('apply_param', { param: { kind: 'hpfHz', channel }, value: snap.hpfHz }).then(() => {
      let p = Promise.resolve();
      snap.eq.forEach((b, i) => {
        p = p.then(() => MM.apply('apply_param', { param: { kind: 'eqFreq', channel, band: i }, value: b.freq }))
          .then(() => MM.apply('apply_param', { param: { kind: 'eqGain', channel, band: i }, value: b.gain }))
          .then(() => MM.apply('apply_param', { param: { kind: 'eqQ', channel, band: i }, value: b.q }));
      });
      return p;
    }).then(() => { MM.abStatus = `active ${MM.abActive} · ch ${channel}`; MM.render(); MM.toast(`Channel ${channel} EQ switched to snapshot ${MM.abActive}`, 'ok'); })
      .catch(() => {});
  }

  MM.runRoomDiagnosis = function () {
    const d = MM._roomDraft();
    const cfg = JSON.parse(JSON.stringify(d));
    // validate & coerce numbers
    cfg.name = (cfg.name || 'Unnamed venue').toString();
    cfg.audienceCapacity = Math.max(0, Math.round(Number(cfg.audienceCapacity) || 0));
    for (const k of ['lengthM', 'widthM', 'heightM']) {
      const v = Number(cfg.dimensions[k]);
      if (!Number.isFinite(v) || v <= 0) { MM.toast('Room dimensions must be positive numbers', 'error'); return; }
      cfg.dimensions[k] = v;
    }
    for (const k of ['floor', 'walls', 'ceiling', 'audience']) {
      const v = Number(cfg.materials[k]);
      if (!Number.isFinite(v) || v < 0 || v > 1) { MM.toast('Absorption coefficients must be between 0 and 1', 'error'); return; }
      cfg.materials[k] = v;
    }
    cfg.speakers = (cfg.speakers || []).map((s, i) => ({
      name: String(s.name || 'Speaker ' + (i + 1)),
      xM: Number(s.xM) || 0, yM: Number(s.yM) || 0, zM: Number(s.zM) || 0,
      aimDeg: Number(s.aimDeg) || 0, coverageAngleDeg: Number(s.coverageAngleDeg) || 90,
    }));
    cfg.subwoofers = (cfg.subwoofers || []).map((s, i) => ({
      name: String(s.name || 'Sub ' + (i + 1)),
      xM: Number(s.xM) || 0, yM: Number(s.yM) || 0, zM: Number(s.zM) || 0,
      maxSpl1m: s.maxSpl1m === null || s.maxSpl1m === '' || s.maxSpl1m === undefined || !Number.isFinite(Number(s.maxSpl1m)) ? null : Number(s.maxSpl1m),
    }));
    if (cfg.measurementMic) {
      cfg.measurementMic = { xM: Number(cfg.measurementMic.xM) || 0, yM: Number(cfg.measurementMic.yM) || 0, zM: Number(cfg.measurementMic.zM) || 1.2 };
    } else cfg.measurementMic = null;
    let measurement = null;
    if (MM.roomUseMeasurement) measurement = MM.roomUseMeasurement;
    else if (MM.roomUseMeasurement === undefined && MM.S.room.measurement) measurement = MM.S.room.measurement;
    MM.apply('room_run', { config: cfg, measurement, eqMoves: [] }).then(() => { MM.toast('Room diagnosis updated', 'ok'); }).catch(() => {});
  };

  MM.exportHistory = function () {
    const rows = (MM.S.history && MM.S.history.adjustments) || [];
    const esc = (v) => '"' + String(v == null ? '' : v).replace(/"/g, '""') + '"';
    const head = ['time', 'channel', 'rule', 'param', 'from', 'to', 'reason', 'risk', 'verified', 'reverted'];
    const lines = [head.join(',')];
    for (const x of rows) {
      const a = x.adjustment || {};
      lines.push([
        new Date(x.appliedMs).toISOString(), x.channel != null ? x.channel : '', x.rule,
        a.param ? a.param.kind : '', a.from, a.to, a.reason, a.risk,
        x.verification ? (x.verification.success ? 'yes' : 'no') : '', x.reverted ? 'yes' : 'no',
      ].map(esc).join(','));
    }
    const blob = new Blob([lines.join('\n')], { type: 'text/csv' });
    const a = document.createElement('a');
    a.href = URL.createObjectURL(blob);
    a.download = 'mixmaster-history-' + new Date().toISOString().slice(0, 19).replace(/[:T]/g, '-') + '.csv';
    document.body.appendChild(a); a.click(); a.remove();
    setTimeout(() => URL.revokeObjectURL(a.href), 2000);
    MM.toast(`Exported ${rows.length} journal row(s)`, 'ok');
  };

  // ---- Event wiring --------------------------------------------------------
  function bind() {
    document.addEventListener('click', (ev) => {
      if (ev.target.closest('input[type="range"], .live-channel-row input')) return;
      const el = ev.target.closest('[data-act]');
      if (!el || el.tagName === 'INPUT' || el.tagName === 'SELECT' || el.tagName === 'OPTION') return;
      const act = el.dataset.act;
      if (act === 'toggle-manual-override') return; // handled by change
      ev.preventDefault();
      MM.act(act, el, ev);
    });

    document.addEventListener('change', (ev) => {
      const t = ev.target;
      if (t.id === 'mode-select') {
        if (MM.S && MM.S.mode !== 'emergencyProtection') MM.prevMode = MM.S.mode;
        MM.apply('set_mode', { mode: t.value }).catch(() => {});
        return;
      }
      const act = t.dataset && t.dataset.act;
      if (act === 'fader' || act === 'master-fader' || act === 'hpf' || act === 'eq-freq' || act === 'eq-gain' || act === 'eq-q' || act === 'comp-thr' || act === 'comp-ratio' || act === 'send-db' || act === 'bus-fader') {
        sendParam(t, act);
        MM.render();
        return;
      }
      if (act === 'set-role') {
        MM.apply('set_role', { channel: Number(t.dataset.ch), role: t.value }).catch(() => {});
        return;
      }
      if (act === 'toggle-manual-override') { MM.manualOverride = t.checked; MM.render(); return; }
      if (act === 'channel-name-input') {
        const v = t.value.trim();
        if (v) MM.apply('set_channel_name', { channel: Number(t.dataset.ch), name: v }).catch(() => {});
        return;
      }
      // draft-bound controls
      bindDraftChange(t);
    });

    document.addEventListener('input', (ev) => {
      const t = ev.target;
      // live numeric labels while dragging
      if (t.dataset.act === 'fader' && t.dataset.ch) {
        const lbl = document.getElementById('fader-val-' + t.dataset.ch);
        if (lbl) lbl.textContent = MM.fmtDbUnit(Number(t.value));
        return;
      }
      if (t.dataset.act === 'hpf') {
        const lbl = document.getElementById('hpf-val');
        if (lbl) lbl.textContent = MM.fmtHz(Number(t.value));
        return;
      }
      // draft inputs (text/number/textarea)
      if (t.dataset.room !== undefined) {
        const d = MM._roomDraft();
        if (t.type === 'number') {
          if (t.value === '') {
            if (t.dataset.room.endsWith('maxSpl1m')) setPath(d, t.dataset.room, null);
          } else {
            const v = Number(t.value);
            if (Number.isFinite(v)) setPath(d, t.dataset.room, v);
          }
        } else setPath(d, t.dataset.room, t.value);
        return;
      }
      if (t.dataset.roomImport !== undefined) { MM.roomImports[t.dataset.roomImport] = t.value; return; }
      if (t.dataset.roomField !== undefined) { MM[t.dataset.roomField] = t.value; return; }
      if (t.dataset.conn !== undefined) { MM.connDraft[t.dataset.conn] = t.type === 'number' ? Number(t.value) : t.value; return; }
      if (t.dataset.cap !== undefined) {
        const cap = MM.captureDraft;
        cap[t.dataset.cap] = t.type === 'number' ? Number(t.value) : t.value;
        return;
      }
      if (t.dataset.reason !== undefined) {
        const r = MM.reasonDraft;
        if (t.type === 'number') r[t.dataset.reason] = Number(t.value);
        else r[t.dataset.reason] = t.value;
        return;
      }
      if (t.dataset.singer !== undefined) {
        if (!MM.singerDraft) MM.singerDraft = {};
        const sk = t.dataset.singer;
        MM.singerDraft[sk] = t.type === 'checkbox' ? t.checked : t.value;
        return;
      }
      if (t.dataset.profile !== undefined) {
        const pd = MM.profileDraft;
        const k = t.dataset.profile;
        pd[k] = t.type === 'number' ? Number(t.value) : t.value;
        return;
      }
      if (t.dataset.field !== undefined) {
        const k = t.dataset.field;
        if (k === 'sceneName') MM.sceneName = t.value;
        else if (k === 'backupPath') MM.backupPath = t.value;
        else if (k === 'operatorNotes') MM.operatorNotes = t.value;
        return;
      }
    });

    document.addEventListener('focusin', (ev) => {
      const t = ev.target;
      if (t.tagName === 'INPUT' || t.tagName === 'TEXTAREA' || t.tagName === 'SELECT') MM.editing = true;
    });
    document.addEventListener('focusout', () => {
      setTimeout(() => {
        const a = document.activeElement;
        if (!a || !(a.tagName === 'INPUT' || a.tagName === 'TEXTAREA' || a.tagName === 'SELECT')) MM.editing = false;
      }, 120);
    });
    document.addEventListener('change', (ev) => {
      const t = ev.target;
      if (t.dataset && (t.dataset.filter !== undefined)) {
        MM.filter[t.dataset.filter] = t.value;
        MM.editing = false;
        MM.render();
      }
    });

    document.addEventListener('keydown', (ev) => {
      const t = ev.target;
      if (t && (t.tagName === 'INPUT' || t.tagName === 'TEXTAREA' || t.tagName === 'SELECT')) return;
      if (ev.key === 'Escape' && MM.live) { MM.live = false; MM.render(); return; }
      if (ev.key === 'l' || ev.key === 'L') { MM.act('live-toggle', document.body, ev); return; }
      if (MM.live) return;
      if (/^[0-9]$/.test(ev.key)) {
        const idx = ev.key === '0' ? 9 : Number(ev.key) - 1;
        if (NAV[idx]) { MM.view = NAV[idx].id; MM.render(); }
        return;
      }
      if (ev.key === 'ArrowRight' || ev.key === 'ArrowLeft') {
        const delta = ev.key === 'ArrowRight' ? 1 : -1;
        MM.selectedChannel = ((MM.selectedChannel || 1) - 1 + delta + 32) % 32 + 1;
        MM.render();
        return;
      }
      if ((ev.key === 'm' || ev.key === 'M') && MM.S && MM.S.link.connected) {
        const entry = MM.chState(MM.selectedChannel || 1);
        if (entry) MM.apply('set_channel_mute', { channel: entry.state.index, muted: !entry.state.muted }).catch(() => {});
      }
    });
  }

  function sendParam(el, act) {
    const ch = Number(el.dataset.ch);
    const band = Number(el.dataset.band);
    const bus = Number(el.dataset.bus);
    const v = Number(el.value);
    if (!Number.isFinite(v)) return;
    let param = null;
    switch (act) {
      case 'fader': param = { kind: 'faderDb', channel: ch }; break;
      case 'master-fader': param = { kind: 'masterDb' }; break;
      case 'hpf': param = { kind: 'hpfHz', channel: ch }; break;
      case 'eq-freq': param = { kind: 'eqFreq', channel: ch, band }; break;
      case 'eq-gain': param = { kind: 'eqGain', channel: ch, band }; break;
      case 'eq-q': param = { kind: 'eqQ', channel: ch, band }; break;
      case 'comp-thr': param = { kind: 'compThreshold', channel: ch }; break;
      case 'comp-ratio': param = { kind: 'compRatio', channel: ch }; break;
      case 'send-db': param = { kind: 'sendDb', channel: ch, bus }; break;
      case 'bus-fader': param = { kind: 'busFaderDb', bus: Number(el.dataset.bus) }; break;
      default: return;
    }
    MM.apply('apply_param', { param, value: v }).catch(() => {});
  }

  function bindDraftChange(t) {
    if (t.dataset.room !== undefined) {
      const d = MM._roomDraft();
      if (t.tagName === 'SELECT') setPath(d, t.dataset.room, t.value);
      else if (t.type === 'number') {
        if (t.value === '' && t.dataset.room.endsWith('maxSpl1m')) setPath(d, t.dataset.room, null);
        else { const v = Number(t.value); if (Number.isFinite(v)) setPath(d, t.dataset.room, v); }
      } else setPath(d, t.dataset.room, t.value);
      if (t.tagName === 'SELECT') MM.render();
      return;
    }
    if (t.dataset.conn !== undefined) {
      MM.connDraft[t.dataset.conn] = t.type === 'checkbox' ? t.checked : (t.type === 'number' ? Number(t.value) : t.value);
      if (t.type === 'checkbox') MM.render();
      return;
    }
    if (t.dataset.cap !== undefined) {
      MM.captureDraft[t.dataset.cap] = t.type === 'checkbox' ? t.checked : (t.type === 'number' ? Number(t.value) : t.value);
      if (t.type === 'checkbox' || t.tagName === 'SELECT') MM.render();
      return;
    }
    if (t.dataset.reason !== undefined) {
      MM.reasonDraft[t.dataset.reason] = t.type === 'checkbox' ? t.checked : (t.type === 'number' ? Number(t.value) : t.value);
      if (t.type === 'checkbox') MM.render();
      return;
    }
    if (t.dataset.profile !== undefined) {
      MM.profileDraft[t.dataset.profile] = t.type === 'checkbox' ? t.checked : t.value;
      return;
    }
  }

  // ---- Boot & polling ------------------------------------------------------
  MM.render();
  bind();

  MM.refresh().then(() => {
    if (MM.S) {
      MM.bootError = null;
      // initialise drafts from snapshot
      MM.operatorNotes = (MM.S.settings.stored && MM.S.settings.stored.operatorNotes) || '';
      MM.render();
    } else {
      MM.bootError = true;
      const main = document.getElementById('main');
      if (main) main.innerHTML = `<div class="empty"><b>Backend not reachable.</b><br>Open this UI inside the MixMaster AI desktop app (Tauri shell).</div>`;
    }
  });

  setInterval(() => {
    if (document.hidden || MM.busy || MM.editing || MM.dragging || MM.polling) return;
    MM.polling = true;
    MM.refresh().then(() => {
      MM.polling = false;
      if (MM.S && !MM.editing) MM.render();
    }).catch(() => { MM.polling = false; });
  }, 900);
})();
