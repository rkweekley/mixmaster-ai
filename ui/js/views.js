/* MixMaster AI — views 1..5: Overview, Mixer, Channels, Buses, Effects.
   All values rendered here come from the live snapshot. Nothing is mocked: when
   capture is not running, measurement slots say so. */
(function () {
  const h = (s) => MM.esc(s);
  const R = (window.Views = window.Views || {});

  const CAT_COLOR = (score) => score >= 80 ? 'good' : score >= 60 ? 'attention' : score >= 40 ? 'warning' : 'bad';

  function page(title, sub, body, actions) {
    return `<div class="view-head"><h1>${h(title)}</h1><span class="sub">${sub || ''}</span><div class="actions">${actions || ''}</div></div>${body}`;
  }

  function noCaptureBanner() {
    const S = MM.S;
    if (!S) return '';
    if (MM.captureActive(S)) return '';
    const n = MM.meterAnalyses(S).length;
    if (n > 0) {
      return `<div class="hint-banner">📡 <b>Console OSC meters active.</b> Levels for ${n} channel${n === 1 ? '' : 's'} come from the X32 <span class="mono">/meters</span> stream — no audio capture or USB card required. Spectrum, spectral balance and feedback analysis need optional audio capture.</div>`;
    }
    return `<div class="hint-banner">🎙 <b>No levels yet.</b> Connect the console and wait for the OSC <span class="mono">/meters</span> stream (no USB card needed), or optionally start audio capture in Settings for spectral analysis. Console state, room tuning and scenes work without either.</div>`;
  }

  function meterDb(db, peak) {
    const pct = MM.dbPct(db);
    const pk = MM.dbPct(peak);
    const cls = MM.levelClass(db);
    return `<div class="meter horiz"><div class="lvl ${cls}" style="width:${pct}%"></div><div class="peak" style="left:${pk}%"></div></div>`;
  }

  function healthBadge(score) {
    const c = CAT_COLOR(score);
    return `<span class="${c} mono">${Math.round(score)}</span>`;
  }

  function analysisFor(ch) {
    return ch && ch.analysis ? ch.analysis : null;
  }

  // ---- 1. Overview ---------------------------------------------------------
  R.overview = function () {
    const S = MM.S;
    const link = S.link, cap = S.capture, health = S.health;
    const recs = S.recommendations || [];
    const events = (S.history && S.history.events) || [];
    const hot = (S.console.channels || []).filter((c) => {
      const a = c.analysis;
      if (!a) return false;
      return a.clipping || (a.feedback && a.feedback.some((f) => f.confidence >= 0.5));
    });
    let body = noCaptureBanner();
    body += `<div class="grid cols-4" style="margin-bottom:12px">
      <div class="stat"><div class="label">Console link</div><div class="value ${link.connected ? 'good' : 'faint'}" style="font-size:17px">${link.connected ? (S.sim ? 'Simulator' : h(link.host + ':' + link.port)) : 'Not connected'}</div><div class="hint">${link.connected ? (S.sim ? 'Test simulator — not a physical X32' : 'X32 ' + (S.console.info ? h(S.console.info.version || '') : '')) : 'Settings → Connect'}</div></div>
      <div class="stat"><div class="label">Mode</div><div class="value" style="font-size:17px">${h(S.modeLabel || MM.modeLabel(S.mode))}</div><div class="hint">${S.mode === 'monitorOnly' ? 'Analysis only' : S.mode === 'autonomous' || S.mode === 'livePerformance' ? 'AI may apply within safety limits' : 'Operator approves changes'}</div></div>
      <div class="stat"><div class="label">Signal source</div><div class="value" style="font-size:17px">${cap.active ? (cap.health && cap.health.receiving ? '<span class="good">Audio capture</span>' : '<span class="attention">Audio waiting</span>') : (MM.meterOnly(S) ? '<span class="good">OSC meters</span>' : '<span class="faint">No levels</span>')}</div><div class="hint">${cap.active && cap.health ? h(cap.health.deviceName) + ' · ' + cap.health.sampleRate + ' Hz' + (MM.meterOnly(S) ? '' : (MM.meterAnalyses(S).length ? ' · OSC meters too' : '')) : (MM.meterAnalyses(S).length ? MM.meterAnalyses(S).length + ' channels from console /meters · no capture needed' : 'Connect the console for OSC meters')}</div></div>
      <div class="stat"><div class="label">Proposals waiting</div><div class="value ${recs.length ? 'ai' : ''}">${recs.length}<small> / ${(S.dropped || []).length} dropped</small></div><div class="hint">Cycle ${S.settings.cycleCount} · ${S.settings.lastCycleMs ? MM.fmtTime(S.settings.lastCycleMs) : '—'}</div></div>
    </div>`;

    body += `<div class="grid cols-3">
      <div class="panel span-2"><header>Mix health <span class="sub">measured from live signal (${cap.active ? 'audio capture' : 'OSC console meters'})</span><span class="right">${health ? `<span class="${CAT_COLOR(health.overall)} mono" style="font-size:20px">${Math.round(health.overall)}</span><span class="muted">/100</span>` : ''}</span></header>
        <div class="body">`;
    if (!health) {
      body += `<div class="empty"><b>No measurement yet.</b><br>Health scores are derived from real levels. Connect the console for OSC meter analysis, or optionally start audio capture in Settings, then run a cycle.</div>`;
    } else {
      body += `<div class="gauge" style="margin-bottom:12px"><div class="fill" style="width:${health.overall}%"></div></div>`;
      for (const c of health.categories) {
        body += `<div class="cat"><div class="name">${h(c.label)}</div><div class="gauge thin"><div class="fill" style="width:${Math.max(0, Math.min(100, c.score))}%"></div></div><div class="score ${CAT_COLOR(c.score)}">${Math.round(c.score)}</div>`;
        if (c.findings && c.findings.length) body += `<div class="cat-findings">${c.findings.map(h).join('<br>')}</div>`;
        body += `</div>`;
      }
    }
    body += `</div></div>
      <div class="panel"><header>Problem channels</header><div class="body">`;
    if (!MM.hasLevels(S)) {
      body += `<div class="empty">No levels yet — channel problems are not assessed.</div>`;
    } else if (!hot.length) {
      body += `<div class="empty">No clipping or feedback risk detected in the latest analysis.</div>`;
    } else {
      body += `<div class="grid" style="gap:8px">`;
      for (const c of hot) {
        const a = c.analysis;
        const ch = c.state;
        body += `<div class="issue ${a.clipping ? 'critical' : 'warning'}">
          <div class="t">Ch ${ch.index} · ${h(ch.name)} ${a.clipping ? '<span class="tag red">CLIPPING</span>' : ''}${a.feedback.some((f) => f.confidence >= 0.5) ? '<span class="tag red">feedback risk</span>' : ''}</div>
          <div class="m">RMS ${MM.fmtDbUnit(a.rmsDb)} · peak ${MM.fmtDbUnit(a.peakDb)} · crest ${a.crestDb.toFixed(1)} dB</div>
          ${a.feedback.filter((f) => f.confidence >= 0.3).map((f) => `<div class="m">peak @ ${Math.round(f.freqHz)} Hz · +${f.prominenceDb.toFixed(1)} dB over local median · confidence ${(f.confidence * 100).toFixed(0)}%</div>`).join('')}
          <div style="margin-top:5px"><button class="btn small" data-act="goto-channel" data-ch="${ch.index}">Open channel</button></div>
        </div>`;
      }
      body += `</div>`;
    }
    body += `</div></div>
      <div class="panel"><header>Recommendations <span class="right"><button class="btn small" data-act="goto" data-view="ai">AI Engineer →</button></span></header><div class="body">`;
    if (!recs.length) {
      body += `<div class="empty">No proposals in the current cycle.${health ? ' The mix is inside the rules\' thresholds or waiting for fresh audio.' : ' Waiting for audio analysis.'}</div>`;
    } else {
      for (const r of recs.slice(0, 4)) {
        body += `<div class="rec" style="margin-bottom:8px"><div class="top"><span class="tag ${r.adjustment.risk === 'high' ? 'red' : r.adjustment.risk === 'medium' ? 'orange' : 'blue'}">${h(r.rule)}</span><span class="title">${h(r.title)}</span></div>
        <div class="expl">${h(r.explanation)}</div>
        <div class="change">${h(r.paramLabel)}: ${MM.fmtDb(r.adjustment.from, 2)} → ${MM.fmtDb(r.adjustment.to, 2)}</div></div>`;
      }
      if (recs.length > 4) body += `<div class="muted small">+ ${recs.length - 4} more in AI Engineer</div>`;
    }
    body += `</div></div>
      <div class="panel span-2"><header>Activity feed <span class="sub">newest first</span></header><div class="body"><div class="feed">`;
    if (!events.length) body += `<div class="empty">No activity recorded yet.</div>`;
    for (const e of events.slice(0, 12)) {
      body += `<div class="item"><span class="t">${MM.fmtTime(e.tsMs)}</span><span class="lvl ${h(e.level)}">${h(e.category || e.level)}</span><span class="msg">${h(e.message)}</span></div>`;
    }
    body += `</div></div></div>
      <div class="panel"><header>Signal chain</header><div class="body small">
        <dl class="kv">
          <dt>Console</dt><dd>${S.console.info ? h(S.console.info.model || 'X32') + ' / ' + h(S.console.info.version || '') + ' · ' + h(S.console.info.name || '') : '—'}</dd>
          <dt>Scene</dt><dd>${h(S.scenes.consoleSceneName || '—')} <span class="faint">#${S.scenes.consoleScene ?? '—'}</span></dd>
          <dt>Link stats</dt><dd>${link.stats ? `queries ${link.stats.queries} · sets ${link.stats.sets} · updates ${link.stats.updates} · errors ${link.stats.errors}` : '—'}</dd>
          <dt>Signal</dt><dd>${cap.active ? 'audio capture' : (MM.meterOnly(S) ? 'OSC console meters (' + MM.meterAnalyses(S).length + ' channels)' : 'none')}</dd>
          <dt>Capture (optional)</dt><dd>${cap.active && cap.health ? `${cap.health.mappedChannels} strips · ${cap.health.blocks} blocks · ${cap.health.droppedBlocks} dropped` : 'off'}</dd>
          <dt>Database</dt><dd class="mono tiny">${h(S.settings.dbPath)}</dd>
        </dl>
        ${link.error ? `<div class="hint-banner red" style="margin-top:8px">${h(link.error)}</div>` : ''}
        ${(S.dropped || []).length ? `<div class="hint-banner" style="margin-top:8px">Safety/rules dropped ${S.dropped.length} proposal(s): ${S.dropped.map((d) => h(d.rule + ' (' + d.reason + ')')).join('; ')}</div>` : ''}
      </div></div>
    </div>`;
    return page('Overview', 'Live state of console link, signal meters and AI engineer', body,
      `<button class="btn small" data-act="cycle">Run cycle now</button><button class="btn small" data-act="undo">Undo last AI change</button>`);
  };

  // ---- 2. Mixer ------------------------------------------------------------
  const BANKS = [
    { label: '1 – 8', from: 1, to: 8 }, { label: '9 – 16', from: 9, to: 16 },
    { label: '17 – 24', from: 17, to: 24 }, { label: '25 – 32', from: 25, to: 32 },
  ];

  R.mixer = function () {
    const S = MM.S;
    const allMode = !(MM.bank >= 0 && BANKS[MM.bank]);
    const bank = allMode ? { from: 1, to: 32, label: 'All 32' } : BANKS[MM.bank];
    let body = noCaptureBanner();
    body += `<div class="panel" style="margin-bottom:10px"><div class="body" style="padding:8px 10px;display:flex;gap:10px;align-items:center;flex-wrap:wrap">
      <span class="muted small">Bank</span>`;
    body += `<button class="btn small bank-btn ${allMode ? 'on' : ''}" data-act="bank" data-bank="-1">All 32</button>`;
    BANKS.forEach((b, i) => {
      body += `<button class="btn small bank-btn ${!allMode && MM.bank === i ? 'on' : ''}" data-act="bank" data-bank="${i}">${b.label}</button>`;
    });
    body += `<span class="muted small" style="margin-left:8px">Group by role</span>
      <select class="field" style="width:auto" id="mixer-role-filter" onchange="MM.roleFilter=this.value;MM.render()">
        <option value="">All channels</option>
        ${MM.ROLES.map((r) => `<option value="${r[0]}" ${MM.roleFilter === r[0] ? 'selected' : ''}>${r[1]}</option>`).join('')}
      </select>
      <span class="faint tiny">Keys: ←/→ select channel · M mute selected · L live mode · 1–9 views</span>
    </div></div>`;

    const chans = (S.console.channels || []).filter((c) => {
      const n = c.state.index;
      if (n < bank.from || n > bank.to) return false;
      if (MM.roleFilter && c.role !== MM.roleFilter) return false;
      return true;
    });
    body += `<div class="mixer-wrap"><div class="strips ${allMode ? 'all32' : ''}">`;
    if (!chans.length) body += `<div class="empty">No channels match the current bank/role filter.</div>`;
    for (const c of chans) {
      const ch = c.state, a = c.analysis;
      const sel = MM.selectedChannel === ch.index;
      const rms = a && a.active ? a.rmsDb : -Infinity;
      const peak = a && a.active ? a.peakDb : -Infinity;
      const fb = a && a.active && a.feedback && a.feedback.some((f) => f.confidence >= 0.5);
      const onSends = (ch.sends || []).map((s, i) => s.on ? i + 1 : 0).filter(Boolean);
      body += `<div class="strip ${sel ? 'selected' : ''} ${ch.muted ? 'muted' : ''}" data-ch="${ch.index}">
        ${fb ? '<span class="fbflag" title="Feedback risk detected"></span>' : ''}
        <div class="colorbar" style="background:${MM.chColor(ch)}"></div>
        <div class="chno">CH ${String(ch.index).padStart(2, '0')}</div>
        <div class="chname" data-act="rename-channel" data-ch="${ch.index}" title="Click to rename">${h(ch.name)}</div>
        <div class="role"><span class="tag" style="color:${MM.roleColor(c.role)};border-color:${MM.roleColor(c.role)}55">${h(MM.roleLabel(c.role))}</span>${c.roleOverride ? '<span class="tiny faint">pinned</span>' : ''}</div>
        <div class="mid">
          <div class="meter vert" style="height:100%"><div class="lvl ${MM.levelClass(rms)}" style="height:${MM.dbPct(rms)}%"></div><div class="peak" style="bottom:${MM.dbPct(peak)}%"></div></div>
          <div class="fader-col">
            <input class="fader-v" type="range" min="-89.5" max="10" step="0.5" value="${ch.db}" data-act="fader" data-ch="${ch.index}" />
            <div class="dbval" id="fader-val-${ch.index}">${MM.fmtDbUnit(ch.db)}</div>
          </div>
        </div>
        <div class="status">
          <span class="${ch.gate.on ? 'on' : ''}" title="Gate ${ch.gate.on ? 'on' : 'off'}">GATE</span>
          <span class="${ch.dyn && ch.dyn.on ? 'on' : ''}" title="Compressor ${ch.dyn && ch.dyn.on ? 'on' : 'off'}">COMP</span>
          <span class="${ch.eq_on ? 'on' : ''}" title="EQ ${ch.eq_on ? 'on' : 'off'}">EQ</span>
          <span class="${S.console.state.soloChannel === ch.index ? 'on' : ''}" title="Solo state reported by the console (read-only: solo is not in MixMaster's writable parameter set)">SOLO</span>
        </div>
        <div class="sends" title="Active bus sends: ${onSends.join(', ') || 'none'}">${Array.from({ length: 16 }, (_, i) => `<i class="${onSends.includes(i + 1) ? 'on' : ''}"></i>`).join('')}</div>
        <div class="btns">
          <button class="${ch.muted ? 'mute-on' : ''}" data-act="mute" data-ch="${ch.index}" title="Mute">M</button>
          <button class="${sel ? 'sel-on' : ''}" data-act="select-channel" data-ch="${ch.index}" title="Select">SEL</button>
        </div>
        <div class="tiny faint" style="margin-top:5px;display:flex;justify-content:space-between">
          <span>gain ${MM.fmtDb(ch.gainDb || 0)}</span><span class="${ch.muted ? 'bad' : ''}">${ch.muted ? 'MUTED' : (a && a.clipping ? 'CLIP' : (a && a.active ? MM.fmtDb(rms, 0) + ' dB' : 'no signal'))}</span>
        </div>
      </div>`;
    }
    // Master strip
    const main = S.console.state.main;
    const st = S.stereo;
    body += `<div class="strip master">
      <div class="colorbar" style="background:linear-gradient(90deg,#5aa7ff,#a855f7)"></div>
      <div class="chno">MAIN LR</div>
      <div class="chname" style="cursor:default">Master</div>
      <div class="role"><span class="tag blue">stereo bus</span></div>
      <div class="mid">
        <div style="flex:1;display:flex;gap:4px;height:100%">
          <div class="meter vert" style="height:100%;flex:1"><div class="lvl ${st ? MM.levelClass(st.lRmsDb) : ''}" style="height:${st ? MM.dbPct(st.lRmsDb) : 0}%"></div></div>
          <div class="meter vert" style="height:100%;flex:1"><div class="lvl ${st ? MM.levelClass(st.rRmsDb) : ''}" style="height:${st ? MM.dbPct(st.rRmsDb) : 0}%"></div></div>
        </div>
        <div class="fader-col">
          <input class="fader-v" type="range" min="-89.5" max="10" step="0.5" value="${main.st_db}" data-act="master-fader" />
          <div class="dbval">${MM.fmtDbUnit(main.st_db)}</div>
        </div>
      </div>
      <div class="status"><span class="${main.eq_on ? 'on' : ''}">EQ</span><span class="${main.st_muted ? 'clip' : ''}">${main.st_muted ? 'MUTE' : 'LIVE'}</span></div>
      <div class="tiny faint" style="margin-top:6px">${st ? `L ${MM.fmtDb(st.lRmsDb)} / R ${MM.fmtDb(st.rRmsDb)} dB<br>corr ${st.correlation.toFixed(2)} · width ${st.widthPct.toFixed(0)}%${st.clipping ? ' · <span class="bad">CLIP</span>' : ''}` : 'Main LR not in capture map (configure in Settings → Audio capture)'}</div>
    </div>`;
    body += `</div></div>`;
    body += `<div class="small muted" style="margin-top:8px">Fader moves are sent as typed <span class="mono">FaderDb</span>/<span class="mono">MasterDb</span> safety-range-checked parameters. Mute writes <span class="mono">/ch/NN/mix/on</span>. Solo is not exposed by the OSC model used here and cannot be toggled from MixMaster.</div>`;
    return page('Mixer', 'Banked channel strips with live meters', body,
      `<button class="btn small primary" data-act="goto" data-view="channels">Channel detail →</button>`);
  };

  // ---- 3. Channels ---------------------------------------------------------
  R.channels = function () {
    const S = MM.S;
    const n = MM.selectedChannel || 1;
    const entry = MM.chState(n);
    if (!entry) return page('Channels', '', '<div class="empty">Console model not available.</div>');
    const ch = entry.state, a = entry.analysis;
    const capOn = MM.captureActive(S);
    const hasLevels = MM.hasLevels(S);
    const meterSource = MM.isMeterAnalysis(a);
    let body = noCaptureBanner();
    body += `<div class="chan-detail"><div class="chan-list">`;
    for (const c of S.console.channels) {
      const s = c.state;
      const act = c.analysis && c.analysis.active;
      body += `<button class="${s.index === n ? 'active' : ''}" data-act="select-channel" data-ch="${s.index}">
        <span class="c" style="background:${MM.chColor(s)}"></span><span class="n">${String(s.index).padStart(2, '0')}</span>
        <span class="nm">${h(s.name)}</span>
        ${s.muted ? '<span class="bad tiny">M</span>' : (act ? `<span class="tiny mono ${MM.levelClass(c.analysis.rmsDb)}">${MM.fmtDb(c.analysis.rmsDb, 0)}</span>` : '<span class="tiny faint">—</span>')}
      </button>`;
    }
    body += `</div><div class="grid" style="gap:12px">`;

    // header panel
    body += `<div class="panel"><header>
      <span style="width:8px;height:18px;border-radius:3px;background:${MM.chColor(ch)};display:inline-block"></span>
      Channel ${ch.index} · <input class="field" style="width:180px;padding:3px 6px" value="${h(ch.name)}" data-act="channel-name-input" data-ch="${ch.index}" id="chan-name-input" />
      <span class="tag" style="color:${MM.roleColor(entry.role)}">${h(MM.roleLabel(entry.role))}${entry.roleConfidence != null ? ' · ' + Math.round(entry.roleConfidence * 100) + '%' : ''}</span>
      ${entry.roleOverride ? '<span class="tag grey">pinned role</span>' : ''}
      <span class="right">
        <select class="field" style="width:auto;padding:3px 6px" data-act="set-role" data-ch="${ch.index}">
          ${MM.ROLES.map((r) => `<option value="${r[0]}" ${entry.role === r[0] ? 'selected' : ''}>${r[1]}</option>`).join('')}
        </select>
        <button class="btn small ${ch.muted ? 'danger' : ''}" data-act="mute" data-ch="${ch.index}">${ch.muted ? 'Unmute' : 'Mute'}</button>
      </span></header><div class="body">
      <div class="grid cols-4" style="gap:10px">
        <div><div class="tiny muted">RMS</div><div class="mono" style="font-size:16px">${a && a.active ? MM.fmtDbUnit(a.rmsDb) : '<span class="faint">—</span>'}</div><div class="tiny faint">${a && a.active ? (meterSource ? 'OSC meter · crest ' + a.crestDb.toFixed(1) + ' dB' : 'crest ' + a.crestDb.toFixed(1) + ' dB · SNR ' + a.snrDb.toFixed(1) + ' dB') : (hasLevels ? 'no signal on channel' : 'no levels')}</div></div>
        <div><div class="tiny muted">Peak</div><div class="mono ${a && a.clipping ? 'bad' : ''}" style="font-size:16px">${a && a.active ? MM.fmtDbUnit(a.peakDb) : '<span class="faint">—</span>'}</div><div class="tiny faint">${a && a.active ? (a.clipping ? (meterSource ? 'CLIPPING · console meter at ceiling' : 'CLIPPING · ' + (a.clipRatio * 100).toFixed(2) + '% samples') : 'no clipping') : ''}</div></div>
        <div><div class="tiny muted">Input gain / trim</div><div class="mono" style="font-size:16px">${MM.fmtDbUnit(ch.gainDb || 0)}</div><div class="tiny faint">trim ${MM.fmtDbUnit(ch.trimDb || 0)} · ${ch.invert ? 'polarity inverted' : 'pol normal'}</div></div>
        <div><div class="tiny muted">Fader</div><div class="mono" style="font-size:16px">${MM.fmtDbUnit(ch.db)}</div><input type="range" min="-89.5" max="10" step="0.5" value="${ch.db}" data-act="fader" data-ch="${ch.index}" style="width:100%" /></div>
      </div>
      ${entry.roleBasis ? `<div class="small muted" style="margin-top:8px">Role basis: ${h(entry.roleBasis)}</div>` : ''}
    </div></div>`;

    // spectrum + AI analysis
    body += `<div class="grid cols-2" style="gap:12px">
      <div class="panel"><header>Live spectrum <span class="sub">${meterSource ? 'requires optional audio capture' : '64 log bands, measured dBFS'}</span></header><div class="body">
        <canvas class="viz" id="ch-spectrum" data-h="190"></canvas>
        ${a && a.active && !meterSource ? `<div class="small muted" style="margin-top:6px">centroid ${MM.fmtHz(a.centroidHz)} · rolloff ${MM.fmtHz(a.rolloffHz)} · flatness ${a.flatness.toFixed(2)} · f0 ${a.f0Hz > 0 ? MM.fmtHz(a.f0Hz) : '—'}</div>` : ''}
      </div></div>
      <div class="panel"><header>AI analysis <span class="sub">${meterSource ? 'measured from console since no audio capture is running' : 'derived from measured features'}</span></header><div class="body">`;
    if (!hasLevels) {
      body += `<div class="empty">No levels yet — this channel is not being measured.</div>`;
    } else if (!a || !a.active) {
      body += `<div class="empty">No signal on this channel in the analysis window.</div>`;
    } else if (meterSource) {
      body += `<dl class="kv">
        <dt>Level source</dt><dd><span class="tag blue">OSC console meter</span> — no audio capture</dd>
        <dt>RMS</dt><dd>${MM.fmtDbUnit(a.rmsDb)}</dd>
        <dt>Peak</dt><dd>${MM.fmtDbUnit(a.peakDb)}</dd>
        <dt>Crest (peak − RMS)</dt><dd>${a.crestDb.toFixed(1)} dB</dd>
        <dt>Clipping</dt><dd>${a.clipping ? '<span class="tag red">at ceiling</span> console meter reporting clipping' : '<span class="tag green">none measured</span>'}</dd>
      </dl>
      <div class="small muted" style="margin-top:8px">Headroom and clipping rules run on console meters alone. Spectral balance, sibilance, mud, noise floor and feedback detection need optional audio capture.</div>`;
    } else {
      const share = (v) => (v * 100).toFixed(1) + '%';
      body += `<dl class="kv">
        <dt>Vocal clarity band (2.5–5 kHz)</dt><dd>${share(a.harshness)} ${a.harshness > 0.22 ? '<span class="tag orange">harsh</span>' : a.harshness < 0.05 ? '<span class="tag yellow">dull</span>' : ''}</dd>
        <dt>Sibilance (4.5–9 kHz)</dt><dd>${share(a.sibilance)} ${a.sibilance > 0.12 ? '<span class="tag orange">sibilant</span>' : ''}</dd>
        <dt>Mud (150–350 Hz)</dt><dd>${share(a.mud)} ${a.mud > 0.3 ? '<span class="tag yellow">congested</span>' : ''}</dd>
        <dt>Bass (60–150 Hz)</dt><dd>${share(a.bassShare)}</dd>
        <dt>Noise floor</dt><dd>${MM.fmtDbUnit(a.noiseFloorDb)} · SNR ${a.snrDb.toFixed(1)} dB</dd>
        <dt>Dynamics</dt><dd>range ${a.dynamicRangeDb.toFixed(1)} dB · transient rate ${a.transientRate.toFixed(2)}/s</dd>
        <dt>DC offset</dt><dd>${a.dcOffset.toFixed(5)}</dd>
        <dt>Feedback risk</dt><dd>${a.feedback.length ? a.feedback.filter((f) => f.confidence >= 0.3).map((f) => `<span class="tag red">${Math.round(f.freqHz)} Hz · ${Math.round(f.confidence * 100)}%</span>`).join(' ') || '<span class="faint">none</span>' : '<span class="faint">none detected</span>'}</dd>
      </dl>`;
      if (a.bandShare && a.bandShare.length) {
        body += `<div class="tiny muted" style="margin-top:8px">Band power share</div><div class="tiny" style="display:flex;gap:3px;flex-wrap:wrap;margin-top:3px">${a.bandShare.map((s, i) => `<span class="tag" title="band ${i}">${(s * 100).toFixed(0)}%</span>`).join('')}</div>`;
      }
      if (entry.roleBasis) body += `<div class="small" style="margin-top:8px">Classification: <b>${h(MM.roleLabel(entry.role))}</b> — ${h(entry.roleBasis)}</div>`;
    }
    body += `</div></div></div>`;

    // Processing: HPF + EQ
    body += `<div class="panel"><header>Channel processing <span class="sub">typed safety-checked parameters</span></header><div class="body">
      <div class="inline-row" style="margin-bottom:10px">
        <span class="tag ${ch.hpf_on ? 'green' : 'grey'}">HPF ${ch.hpf_on ? 'ON' : 'OFF'}</span>
        <span class="small muted">High-pass corner</span>
        <input type="range" min="20" max="400" step="1" value="${ch.hpf_hz}" data-act="hpf" data-ch="${ch.index}" style="width:180px" />
        <span class="mono small" id="hpf-val">${MM.fmtHz(ch.hpf_hz)}</span>
        <span class="tag ${ch.eq_on ? 'green' : 'grey'}" style="margin-left:10px">EQ ${ch.eq_on ? 'ON' : 'OFF'}</span>
        <span class="small muted">HPF on/off and EQ bypass are console-front-panel controls; MixMaster adjusts the parameter values.</span>
      </div>
      <div style="display:flex;gap:14px;flex-wrap:wrap">
        <div style="flex:1;min-width:300px">
          <canvas class="viz" id="ch-eq" data-h="220"></canvas>
          <div class="tiny faint" style="margin-top:4px">Drag a band handle to change its frequency and gain (writes <span class="mono">EqFreq</span> + <span class="mono">EqGain</span>). Click a handle to pick the band below.</div>
        </div>
        <div style="flex:1;min-width:330px" class="eq-grid">
          ${(ch.eq || []).map((b, i) => `
          <div class="eq-band" style="border-color:${MM.selectedBand === i ? '#4f8cff' : ''}">
            <div class="h"><span>BAND ${i + 1}${i === 0 ? ' · LCut' : i === 3 ? ' · slice/PEQ' : ''}</span><span class="tag ${i === 0 || i === 3 ? 'grey' : 'blue'}">${i === 0 ? 'cut' : i === 1 ? 'LShv' : i === 2 ? 'PEQ' : 'VEQ'}</span></div>
            <div class="row"><span>Freq</span><input type="range" min="20" max="20000" step="1" value="${b.freq}" data-act="eq-freq" data-ch="${ch.index}" data-band="${i}" /><span class="v">${MM.fmtHz(b.freq)}</span></div>
            <div class="row"><span>Gain</span><input type="range" min="-15" max="15" step="0.5" value="${b.gain}" data-act="eq-gain" data-ch="${ch.index}" data-band="${i}" /><span class="v">${MM.fmtDb(b.gain, 1)} dB</span></div>
            <div class="row"><span>Q</span><input type="range" min="0.3" max="10" step="0.1" value="${b.q}" data-act="eq-q" data-ch="${ch.index}" data-band="${i}" /><span class="v">${Number(b.q).toFixed(2)}</span></div>
          </div>`).join('')}
        </div>
      </div>
      <div class="inline-row" style="margin-top:10px">
        <span class="small muted">A/B compare (this channel's HPF & 4-band EQ)</span>
        <button class="btn small" data-act="eq-store-a">Store A</button>
        <button class="btn small" data-act="eq-store-b">Store B</button>
        <button class="btn small primary" data-act="eq-switch-ab">Switch A ⇄ B</button>
        <span class="small muted" id="eq-ab-state">${h(MM.abStatus || 'no snapshots stored')}</span>
      </div>
    </div></div>`;

    // Dynamics
    const dyn = ch.dyn || {};
    body += `<div class="panel"><header>Dynamics <span class="sub">readouts + safety-checked compressor controls</span></header><div class="body">
      <div class="grid cols-4" style="gap:10px">
        <div>
          <div class="tiny muted">Compressor threshold</div>
          <input type="range" min="-60" max="0" step="0.5" value="${dyn.thr_db}" data-act="comp-thr" data-ch="${ch.index}" style="width:100%" />
          <div class="mono small">${MM.fmtDbUnit(dyn.thr_db)}</div>
          <div class="tiny faint">${dyn.on ? 'compressor on' : 'compressor off (bypassed on console)'} · ratio ${Number(dyn.ratio || 0).toFixed(1)}:1</div>
        </div>
        <div>
          <div class="tiny muted">Compressor ratio</div>
          <input type="range" min="1" max="20" step="0.5" value="${dyn.ratio}" data-act="comp-ratio" data-ch="${ch.index}" style="width:100%" />
          <div class="mono small">${Number(dyn.ratio || 0).toFixed(1)} : 1</div>
          <div class="tiny faint">attack ${dyn.attack_ms?.toFixed(1) ?? '—'} ms · hold ${dyn.hold_ms?.toFixed(1) ?? '—'} ms · release ${dyn.release_ms?.toFixed(1) ?? '—'} ms · mix ${dyn.mix_pct?.toFixed(0) ?? '—'}%</div>
        </div>
        <div>
          <div class="tiny muted">Gate</div>
          <div class="mono small">${ch.gate.on ? 'ON' : 'OFF'} · thr ${MM.fmtDbUnit(ch.gate.thr_db)}</div>
          <div class="tiny faint">range ${ch.gate.range_db} dB · attack ${ch.gate.attack_ms} ms · hold ${ch.gate.hold_ms} ms · release ${ch.gate.release_ms} ms</div>
        </div>
        <div>
          <div class="tiny muted">Pan</div>
          <div class="mono small">${((ch.pan || 0) * 100).toFixed(0)}%</div>
          <div class="tiny faint">Input source ${ch.source} · index ${ch.index}</div>
        </div>
      </div>
    </div></div>`;

    // Sends
    body += `<div class="panel"><header>Bus & FX sends <span class="sub">send levels are safety-checked; on/off is a console routing control and shown read-only</span></header><div class="body">
      <div class="table-scroll" style="max-height:240px"><table class="tbl"><thead><tr><th>Bus</th><th>On</th><th>Send level</th><th>Level dB</th></tr></thead><tbody>`;
    (ch.sends || []).forEach((s, i) => {
      const db = s.level <= 1 / 4096 ? -Infinity : 20 * Math.log10(s.level);
      body += `<tr><td class="mono">Bus ${String(i + 1).padStart(2, '0')}</td><td>${s.on ? '<span class="tag green">ON</span>' : '<span class="tag grey">off</span>'}</td>
        <td><input type="range" min="-89.5" max="10" step="0.5" value="${isFinite(db) ? db.toFixed(1) : -89.5}" data-act="send-db" data-ch="${ch.index}" data-bus="${i}" ${s.on ? '' : 'disabled'} style="width:100%" /></td>
        <td class="mono">${isFinite(db) ? MM.fmtDbUnit(db) : '−∞'}</td></tr>`;
    });
    body += `</tbody></table></div>
      <div class="tiny faint" style="margin-top:6px">FX sends are part of the bus send matrix (FX returns 1–8 are fed by the internal FX buses); the console routes them — MixMaster only adjusts levels for sends that are already enabled.</div>
    </div></div>`;

    // Recommendations + history for this channel
    const recs = (S.recommendations || []).filter((r) => r.channel === n);
    const hist = ((S.history && S.history.adjustments) || []).filter((x) => x.channel === n);
    body += `<div class="grid cols-2" style="gap:12px">
      <div class="panel"><header>Recommendations for this channel</header><div class="body">`;
    if (!recs.length) body += `<div class="empty">No open proposals for channel ${n}.</div>`;
    for (const r of recs) {
      body += `<div class="rec" style="margin-bottom:8px"><div class="top"><span class="tag ${r.adjustment.risk === 'high' ? 'red' : r.adjustment.risk === 'medium' ? 'orange' : 'blue'}">${h(r.rule)}</span><span class="title">${h(r.title)}</span></div>
        <div class="expl">${h(r.explanation)}</div>
        <div class="change">${h(r.paramLabel)}: ${MM.fmtDb(r.adjustment.from, 2)} → ${MM.fmtDb(r.adjustment.to, 2)}</div>
        <div class="meta"><span>confidence ${(r.adjustment.confidence * 100).toFixed(0)}%</span><span>risk ${h(r.adjustment.risk)}</span><span>${h(r.adjustment.expectedEffect)}</span></div>
        <div class="actions"><button class="btn small good" data-act="rec-apply" data-id="${h(r.id)}" ${r.canApply ? '' : 'disabled'}>Apply</button><button class="btn small" data-act="rec-reject" data-id="${h(r.id)}">Reject</button></div>
        ${r.canApply ? '' : `<div class="note">${h(r.applyNote || 'Safety controller blocks this right now.')}</div>`}
      </div>`;
    }
    body += `</div></div><div class="panel"><header>Channel history</header><div class="body">`;
    if (!hist.length) body += `<div class="empty">No journaled adjustments for channel ${n}.</div>`;
    for (const x of hist.slice(0, 10)) {
      body += `<div class="small" style="padding:4px 0;border-bottom:1px solid var(--line-soft)"><span class="mono faint">${MM.fmtTime(x.appliedMs)}</span> · <span class="tag">${h(x.rule)}</span> ${h(x.adjustment.param.kind || '')} ${MM.fmtDb(x.adjustment.from, 2)} → ${MM.fmtDb(x.adjustment.to, 2)} ${x.reverted ? '<span class="tag red">reverted</span>' : (x.verification ? (x.verification.success ? '<span class="tag green">verified</span>' : '<span class="tag orange">not verified</span>') : '')}</div>`;
    }
    body += `</div></div></div></div></div>`;
    return page('Channels', `Channel ${n} — ${h(ch.name)}`, body,
      `<button class="btn small" data-act="undo">Undo last AI change</button>`);
  };

  // ---- 4. Buses ------------------------------------------------------------
  R.buses = function () {
    const S = MM.S;
    const buses = S.console.state.buses || [];
    let body = noCaptureBanner();
    body += `<div class="hint-banner blue">Bus audio is not part of the capture feed unless you route bus outputs to the USB card: bus strips show console state (faders, mutes, EQ) and which channels feed them, not invented bus meters.</div>`;
    body += `<div class="grid cols-auto" style="gap:10px">`;
    for (const b of buses) {
      const feeders = (S.console.channels || []).filter((c) => c.state.sends && c.state.sends[b.index - 1] && c.state.sends[b.index - 1].on);
      body += `<div class="panel"><header><span style="width:6px;height:16px;border-radius:3px;background:${MM.chColors[(b.color || 0) % MM.chColors.length]};display:inline-block"></span> Bus ${b.index} · ${h(b.name)} <span class="right"><span class="tag ${b.muted ? 'red' : 'green'}">${b.muted ? 'MUTED' : 'active'}</span></span></header>
        <div class="body">
          <div class="form">
            <label>Fader ${MM.fmtDbUnit(b.db)}</label>
            <input type="range" min="-89.5" max="10" step="0.5" value="${b.db}" data-act="bus-fader" data-bus="${b.index}" />
          </div>
          <div class="tiny faint" style="margin-top:6px">pan ${((b.pan || 0) * 100).toFixed(0)}% · EQ ${b.eq_on ? 'on' : 'off'} · dynamics ${b.dyn && b.dyn.on ? 'on' : 'off'}</div>
          <div class="tiny muted" style="margin-top:8px">Fed by ${feeders.length} channel${feeders.length === 1 ? '' : 's'}${feeders.length ? ': ' + feeders.map((c) => h(c.state.name || ('Ch ' + c.state.index))).join(', ') : ''}</div>
        </div></div>`;
    }
    body += `</div>`;
    const matrix = S.console.state.matrix || [], dcas = S.console.state.dcas || [];
    body += `<div class="grid cols-2" style="gap:12px;margin-top:12px">
      <div class="panel"><header>Matrix outputs <span class="sub">read-only view</span></header><div class="body">`;
    if (!matrix.length) body += `<div class="empty">No matrix data in the console model.</div>`;
    matrix.forEach((m) => {
      body += `<div class="small" style="padding:4px 0;border-bottom:1px solid var(--line-soft)">Matrix ${m.index} · ${h(m.name || '')} · ${MM.fmtDbUnit(m.db)} ${m.muted ? '<span class="tag red">muted</span>' : ''}</div>`;
    });
    body += `</div></div><div class="panel"><header>DCAs <span class="sub">read-only view</span></header><div class="body">`;
    if (!dcas.length) body += `<div class="empty">No DCA data in the console model.</div>`;
    dcas.forEach((d) => {
      body += `<div class="small" style="padding:4px 0;border-bottom:1px solid var(--line-soft)">DCA ${d.index} · ${h(d.name || '')} · ${MM.fmtDbUnit(d.db)} ${d.muted ? '<span class="tag red">muted</span>' : ''}</div>`;
    });
    body += `</div></div></div>`;
    return page('Buses', '16 mix buses, matrix and DCA overview', body, '');
  };

  // ---- 5. Effects ----------------------------------------------------------
  R.effects = function () {
    const S = MM.S;
    const st = S.console.state;
    let body = `<div class="hint-banner blue">MixMaster reads the console's FX returns and the send matrix. Full effects-rack editing (changing FX type/parameters) is done on the console; it is outside the typed safety surface so the AI cannot change it.</div>`;
    body += `<div class="grid cols-auto" style="gap:10px">`;
    for (const fx of st.fxReturns || []) {
      const feeding = (st.channels || []).filter((c) => c.sends && c.sends[fx.index - 1] && c.sends[fx.index - 1].on).length;
      body += `<div class="panel"><header>FX Return ${fx.index} · ${h(fx.name)} <span class="right"><span class="tag ${fx.muted ? 'red' : 'green'}">${fx.muted ? 'MUTED' : 'active'}</span></span></header><div class="body">
        <div class="mono" style="font-size:20px">${MM.fmtDbUnit(fx.db)}</div>
        <div class="tiny faint" style="margin-top:4px">EQ ${fx.eq_on ? 'on' : 'off'} · ${feeding} active send${feeding === 1 ? '' : 's'} in matrix</div>
        <div class="tiny muted" style="margin-top:8px">Feeder mapping is by send position in the console model; verify FX bus assignments on the X32 routing page.</div>
      </div></div>`;
    }
    body += `</div>`;
    body += `<div class="panel" style="margin-top:12px"><header>FX send matrix <span class="sub">channels with any send enabled</span></header><div class="body flush"><div class="table-scroll" style="max-height:420px"><table class="tbl"><thead><tr><th>Channel</th><th>Name</th><th>Active sends</th><th>Send levels (dB)</th></tr></thead><tbody>`;
    let rows = 0;
    for (const c of st.channels || []) {
      const on = (c.sends || []).map((s, i) => s.on ? { bus: i + 1, db: s.level <= 1 / 4096 ? -Infinity : 20 * Math.log10(s.level) } : null).filter(Boolean);
      if (!on.length) continue;
      rows++;
      body += `<tr><td class="mono">${String(c.index).padStart(2, '0')}</td><td>${h(c.name)}</td><td>${on.map((s) => `<span class="tag blue">Bus ${s.bus}</span>`).join(' ')}</td><td class="mono small">${on.map((s) => `B${s.bus}: ${isFinite(s.db) ? MM.fmtDb(s.db, 1) : '−∞'}`).join(' · ')}</td></tr>`;
    }
    if (!rows) body += `<tr><td colspan="4"><div class="empty">No sends enabled on any channel.</div></td></tr>`;
    body += `</tbody></table></div></div></div>`;
    return page('Effects', 'FX returns and send matrix', body, '');
  };
})();
