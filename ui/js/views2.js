/* MixMaster AI — views 6..10 (AI Engineer, Room Tuning, Scenes & Profiles,
   History, Settings) plus the Live Performance interface. */
(function () {
  const h = (s) => MM.esc(s);
  const R = (window.Views = window.Views || {});
  function page(title, sub, body, actions) {
    return `<div class="view-head"><h1>${h(title)}</h1><span class="sub">${sub || ''}</span><div class="actions">${actions || ''}</div></div>${body}`;
  }
  const CAT_COLOR = (score) => score >= 80 ? 'good' : score >= 60 ? 'attention' : score >= 40 ? 'warning' : 'bad';

  // ---- 6. AI Engineer ------------------------------------------------------
  R.ai = function () {
    const S = MM.S;
    const health = S.health, plan = S.plan, recs = S.recommendations || [];
    let body = '';
    const meterOnly = MM.meterOnly(S);
    if (!MM.captureActive(S) && meterOnly) {
      body += `<div class="hint-banner">📡 <b>Running on console OSC meters.</b> No audio capture is running. Scores and problems below are derived from the X32 <span class="mono">/meters</span> stream (RMS, peak, crest, clipping); spectral balance and feedback detection stay empty until optional audio capture is started.</div>`;
    } else if (!MM.hasLevels(S)) {
      body += `<div class="hint-banner">🎙 <b>No levels yet.</b> Connect the console for the OSC <span class="mono">/meters</span> stream, or optionally start audio capture in Settings. Scores stay empty until a measurement source is live.</div>`;
    }
    body += `<div class="grid cols-3" style="gap:12px">
      <div class="panel span-2"><header>Mix analysis <span class="sub">each score derives from measured DSP features</span><span class="right">${health ? `<span class="${CAT_COLOR(health.overall)} mono" style="font-size:20px">${Math.round(health.overall)}</span><span class="muted">/100</span>` : ''}</span></header><div class="body">`;
    if (!health) {
      body += `<div class="empty"><b>No analysis yet.</b> Connect the console for OSC meters (no capture needed) or start optional audio capture in Settings, then run a cycle.</div>`;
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
    const problems = [];
    for (const c of S.console.channels || []) {
      const a = c.analysis;
      if (!a || !a.active) continue;
      const flags = [];
      if (a.clipping) flags.push('clipping');
      if (a.feedback && a.feedback.some((f) => f.confidence >= 0.4)) flags.push('feedback risk');
      if (a.harshness > 0.22) flags.push('harsh 2.5–5k');
      if (a.mud > 0.3) flags.push('mud 150–350');
      if (a.sibilance > 0.12) flags.push('sibilance');
      if (a.crestDb < 6) flags.push('compressed crest');
      if (flags.length) problems.push({ c, a, flags });
    }
    if (!MM.hasLevels(S)) body += `<div class="empty">No levels yet — not assessed.</div>`;
    else if (!problems.length) body += `<div class="empty">No channel exceeds the measured thresholds in this cycle.</div>`;
    else {
      for (const p of problems.slice(0, 10)) {
        body += `<div class="issue ${p.flags.includes('clipping') || p.flags.includes('feedback risk') ? 'critical' : 'attention'}" style="margin-bottom:6px">
          <div class="t"><span class="mono">${String(p.c.state.index).padStart(2, '0')}</span> ${h(p.c.state.name)} <span class="tag">${h(MM.roleLabel(p.c.role))}</span></div>
          <div class="small" style="margin-top:3px">${p.flags.map((f) => `<span class="tag ${f === 'clipping' || f === 'feedback risk' ? 'red' : 'yellow'}">${h(f)}</span>`).join(' ')}</div>
          <div class="m">RMS ${MM.fmtDbUnit(p.a.rmsDb)} · peak ${MM.fmtDbUnit(p.a.peakDb)} · crest ${p.a.crestDb.toFixed(1)} dB</div>
          <button class="btn small" style="margin-top:5px" data-act="goto-channel" data-ch="${p.c.state.index}">Open channel</button>
        </div>`;
      }
    }
    body += `</div></div></div>`;

    // Soundcheck checklist (spec §12 Mode 4) — always visible in the AI Engineer view.
    const steps = S.soundcheck || [];
    if (steps.length) {
      const badge = { passed: 'green', attention: 'red', ready: 'grey', pending: 'grey' };
      body += `<div class="panel" style="margin-top:12px"><header>Soundcheck checklist <span class="sub">guided order · status derived from live measurements</span></header><div class="body"><table class="tbl"><thead><tr><th>#</th><th>Step</th><th>Status</th><th>Notes</th></tr></thead><tbody>`;
      steps.forEach((s, i) => {
        body += `<tr><td class="mono">${i + 1}</td><td>${h(s.title)}<div class="tiny muted">${h(s.guidance)}</div></td><td><span class="tag ${badge[s.status] || 'grey'}">${h(s.status)}</span></td><td class="small">${h(s.detail)}</td></tr>`;
      });
      body += `</tbody></table></div></div>`;
    }

    // Recommendations
    body += `<div class="panel" style="margin-top:12px"><header>Recommendations <span class="sub">${recs.length} open · ${(S.dropped || []).length} dropped by rules/safety</span>
      <span class="right"><button class="btn small" data-act="clear-rejections">Clear rejected</button><button class="btn small" data-act="cycle">Run cycle</button></span></header><div class="body">`;
    if (!recs.length) body += `<div class="empty">No open recommendations. Run a cycle with live audio; proposals appear when a rule detects a measured issue and the safety controller allows it.</div>`;
    for (const r of recs) {
      body += `<div class="rec" style="margin-bottom:8px">
        <div class="top">
          <span class="tag ${r.adjustment.risk === 'high' ? 'red' : r.adjustment.risk === 'medium' ? 'orange' : 'blue'}">${h(r.rule)}</span>
          <span class="title">${h(r.title)}</span>
          ${r.channel ? `<span class="tag">Ch ${r.channel}</span>` : ''}
          <span class="tag ${r.canApply ? 'green' : 'orange'}">${r.canApply ? 'allowed by safety' : 'blocked now'}</span>
        </div>
        <div class="expl"><b>Detected:</b> ${h(r.explanation)}</div>
        <div><span class="change">${h(r.paramLabel)}: ${MM.fmtDb(r.adjustment.from, 2)} → ${MM.fmtDb(r.adjustment.to, 2)}</span></div>
        <div class="meta"><span><b>Expected benefit:</b> ${h(r.adjustment.expectedEffect)}</span><span>confidence ${(r.adjustment.confidence * 100).toFixed(0)}%</span><span>risk ${h(r.adjustment.risk)}</span></div>
        <div class="actions">
          <button class="btn small good" data-act="rec-apply" data-id="${h(r.id)}" ${r.canApply ? '' : 'disabled'}>Apply</button>
          <button class="btn small" data-act="rec-reject" data-id="${h(r.id)}">Reject</button>
          <button class="btn small" data-act="undo">Undo last change</button>
        </div>
        ${r.canApply ? '' : `<div class="note">${h(r.applyNote || 'Safety controller blocks this right now.')}</div>`}
      </div>`;
    }
    body += `</div></div>`;

    // Reasoning layer + activity
    body += `<div class="grid cols-2" style="gap:12px;margin-top:12px">
      <div class="panel"><header>Reasoning layer <span class="sub">advisory · out of the audio loop</span><span class="right"><span class="tag ${S.reasoning.enabled ? 'blue' : 'grey'}">${S.reasoning.enabled ? 'enabled' : 'disabled'}</span></span></header><div class="body">
        <div class="inline-row" style="margin-bottom:10px">
          <button class="btn small primary" data-act="run-reasoning">Evaluate mix</button>
          <button class="btn small" data-act="local-plan">Deterministic ranking</button>
          <span class="small muted">${S.reasoning.enabled ? h(S.reasoning.model) + ' @ ' + h(S.reasoning.endpoint) : 'No model call will be made; configure in Settings → Reasoning layer'}</span>
        </div>`;
    if (!plan) {
      body += `<div class="empty">No reasoning plan yet. "Evaluate mix" calls the configured model (or returns the deterministic ranking when disabled); the model may only rank existing recommendation IDs and explain — it never invents parameters.</div>`;
    } else {
      const isLlm = plan.source === 'llm';
      body += `<div class="inline-row" style="margin-bottom:8px"><span class="tag ${isLlm ? 'blue' : 'grey'}">${isLlm ? 'LLM plan · ' + h(plan.model) : 'deterministic ranking'}</span><span class="tiny faint">${plan.candidatesEvaluated} candidates evaluated${plan.droppedUnknownIds ? ' · ' + plan.droppedUnknownIds + ' unknown ID(s) dropped' : ''}</span></div>
        ${plan.error ? `<div class="hint-banner">${h(plan.error)}</div>` : ''}
        <div class="plan-wrap"><div class="small">${h(plan.brief.summary)}</div>`;
      for (const p of plan.brief.priorities) {
        body += `<div class="prio"><div class="rank">#${p.rank} · ${h((p.recommendationIds || []).join(', '))}</div><div class="t">${h(p.title)}</div><div class="w">${h(p.why)}</div><div class="impact">→ ${h(p.expectedImpact)}</div></div>`;
      }
      if (!plan.brief.priorities.length) body += `<div class="empty">No priorities — nothing recommended to change.</div>`;
      if (plan.brief.leaveAlone && plan.brief.leaveAlone.length) {
        body += `<div><div class="small muted" style="margin-bottom:3px">Leave alone</div><ul class="leave" style="margin:0;padding-left:16px">${plan.brief.leaveAlone.map((x) => `<li>${h(x)}</li>`).join('')}</ul></div>`;
      }
      body += `</div>`;
    }
    body += `</div></div>
      <div class="panel"><header>AI activity <span class="sub">applied, verified, reverted, reasoning</span></header><div class="body"><div class="feed">`;
    const feed = (S.activity || []).slice().reverse();
    if (!feed.length) body += `<div class="empty">No activity yet.</div>`;
    for (const e of feed.slice(0, 40)) {
      body += `<div class="item"><span class="t">${MM.fmtTime(e.tsMs)}</span><span class="lvl ${h(e.level)}">${h(e.category)}</span><span class="msg">${h(e.message)}</span></div>`;
    }
    body += `</div></div></div></div>`;
    return page('AI Engineer', 'Measured analysis, proposals, priorities', body,
      `<button class="btn small" data-act="undo">Undo last AI change</button>`);
  };

  // ---- 7. Room Tuning ------------------------------------------------------
  function roomDraft() {
    const S = MM.S;
    if (!MM.roomDraft) {
      const cfg = S && S.room && S.room.config;
      if (cfg) MM.roomDraft = JSON.parse(JSON.stringify(cfg));
      else {
        MM.roomDraft = {
          name: 'New venue',
          dimensions: { lengthM: 15, widthM: 10, heightM: 4 },
          audienceCapacity: 150,
          materials: { floor: 0.15, walls: 0.10, ceiling: 0.30, audience: 0.45 },
          speakers: [
            { name: 'Main L', xM: 2, yM: 1, zM: 2.4, aimDeg: 8, coverageAngleDeg: 90 },
            { name: 'Main R', xM: 12, yM: 1, zM: 2.4, aimDeg: -8, coverageAngleDeg: 90 },
          ],
          subwoofers: [],
          measurementMic: { xM: 7.5, yM: 9, zM: 1.2 },
          programme: 'music',
        };
      }
    }
    return MM.roomDraft;
  }
  R.ensureRoomDraft = roomDraft;
  R._roomDraft = roomDraft;
  MM._roomDraft = roomDraft;

  R.room = function () {
    const S = MM.S;
    const d = roomDraft();
    const view = S.room.view;
    const venues = S.room.venues || [];
    if (!MM.roomImports) MM.roomImports = { rt60: '', response: '', rt60Parsed: S.room.measurement ? S.room.measurement.rt60BandsS : null, responseParsed: S.room.measurement ? S.room.measurement.frequencyResponse : null, source: S.room.measurement ? S.room.measurement.source : '' };
    const imp = MM.roomImports;
    let body = `<div class="hint-banner blue">Room acoustics, PA coverage and mic placement are diagnosed separately from channel processing. Channel EQ is never proposed as a cure for a room problem — each issue is tagged with its domain.</div>`;

    body += `<div class="grid cols-2" style="gap:12px">
      <div class="panel"><header>Room & programme</header><div class="body"><div class="form">
        <div class="f"><label>Venue name</label><input type="text" value="${h(d.name)}" data-room="name" /></div>
        <div class="row">
          <div class="f"><label>Length (m)</label><input type="number" step="0.1" min="1" value="${d.dimensions.lengthM}" data-room="dimensions.lengthM" /></div>
          <div class="f"><label>Width (m)</label><input type="number" step="0.1" min="1" value="${d.dimensions.widthM}" data-room="dimensions.widthM" /></div>
          <div class="f"><label>Height (m)</label><input type="number" step="0.1" min="1" value="${d.dimensions.heightM}" data-room="dimensions.heightM" /></div>
        </div>
        <div class="row">
          <div class="f"><label>Audience capacity</label><input type="number" min="0" value="${d.audienceCapacity}" data-room="audienceCapacity" /></div>
          <div class="f"><label>Programme (RT60 target)</label><select data-room="programme">
            ${[['speech', 'Speech (church / conference)'], ['music', 'General live music'], ['amplified_music', 'Amplified rock / pop']].map(([v, l]) => `<option value="${v}" ${d.programme === v ? 'selected' : ''}>${l}</option>`).join('')}
          </select></div>
        </div>
        <div class="row">
          <div class="f"><label>Floor absorption (0–1)</label><input type="number" step="0.01" min="0" max="1" value="${d.materials.floor}" data-room="materials.floor" /></div>
          <div class="f"><label>Wall absorption</label><input type="number" step="0.01" min="0" max="1" value="${d.materials.walls}" data-room="materials.walls" /></div>
          <div class="f"><label>Ceiling absorption</label><input type="number" step="0.01" min="0" max="1" value="${d.materials.ceiling}" data-room="materials.ceiling" /></div>
          <div class="f"><label>Audience absorption</label><input type="number" step="0.01" min="0" max="1" value="${d.materials.audience}" data-room="materials.audience" /></div>
        </div>
        <div class="hint">Absorption coefficients are the operator's estimate of the actual finishes; RT60 is computed from them (Sabine) unless a measured RT60 is imported below.</div>
      </div></div></div>

      <div class="panel"><header>Loudspeakers <span class="right"><button class="btn small" data-act="room-add-speaker">+ Speaker</button><button class="btn small" data-act="room-add-sub">+ Subwoofer</button></span></header><div class="body"><div class="form">`;
    d.speakers.forEach((s, i) => {
      body += `<div style="border:1px solid var(--line-soft);border-radius:7px;padding:8px;margin-bottom:6px">
        <div class="inline-row" style="margin-bottom:5px"><input type="text" style="flex:2" value="${h(s.name)}" data-room="speakers.${i}.name" placeholder="Name" /><button class="btn small danger" data-act="room-remove-speaker" data-i="${i}">Remove</button></div>
        <div class="row">
          <div class="f"><label>x (m across)</label><input type="number" step="0.1" value="${s.xM}" data-room="speakers.${i}.xM" /></div>
          <div class="f"><label>y (m depth)</label><input type="number" step="0.1" value="${s.yM}" data-room="speakers.${i}.yM" /></div>
          <div class="f"><label>z (m height)</label><input type="number" step="0.1" value="${s.zM}" data-room="speakers.${i}.zM" /></div>
          <div class="f"><label>Aim °</label><input type="number" step="1" value="${s.aimDeg}" data-room="speakers.${i}.aimDeg" /></div>
          <div class="f"><label>Coverage ° (-6 dB)</label><input type="number" step="1" value="${s.coverageAngleDeg}" data-room="speakers.${i}.coverageAngleDeg" /></div>
        </div>
      </div>`;
    });
    if (!d.speakers.length) body += `<div class="empty">No speakers configured — PA coverage cannot be assessed.</div>`;
    d.subwoofers.forEach((s, i) => {
      body += `<div style="border:1px solid var(--line-soft);border-radius:7px;padding:8px;margin-bottom:6px">
        <div class="inline-row" style="margin-bottom:5px"><span style="flex:2;font-size:12px">Subwoofer: ${h(s.name)}</span><button class="btn small danger" data-act="room-remove-sub" data-i="${i}">Remove</button></div>
        <div class="row">
          <div class="f"><label>Name</label><input type="text" value="${h(s.name)}" data-room="subwoofers.${i}.name" /></div>
          <div class="f"><label>x</label><input type="number" step="0.1" value="${s.xM}" data-room="subwoofers.${i}.xM" /></div>
          <div class="f"><label>y</label><input type="number" step="0.1" value="${s.yM}" data-room="subwoofers.${i}.yM" /></div>
          <div class="f"><label>z</label><input type="number" step="0.1" value="${s.zM}" data-room="subwoofers.${i}.zM" /></div>
          <div class="f"><label>Max SPL @1m</label><input type="number" step="1" value="${s.maxSpl1m ?? ''}" data-room="subwoofers.${i}.maxSpl1m" placeholder="optional" /></div>
        </div>
      </div>`;
    });
    const mic = d.measurementMic || { xM: 0, yM: 0, zM: 1.2 };
    body += `<div style="border:1px solid var(--line-soft);border-radius:7px;padding:8px">
        <div class="small" style="margin-bottom:5px">Measurement microphone position (optional; used for mic-placement checks)</div>
        <div class="row">
          <div class="f"><label>x (m)</label><input type="number" step="0.1" value="${mic.xM}" data-room="measurementMic.xM" /></div>
          <div class="f"><label>y (m)</label><input type="number" step="0.1" value="${mic.yM}" data-room="measurementMic.yM" /></div>
          <div class="f"><label>z (m)</label><input type="number" step="0.1" value="${mic.zM}" data-room="measurementMic.zM" /></div>
        </div>
      </div>
      </div></div></div>`;

    // Measurement import + venues
    body += `<div class="grid cols-2" style="gap:12px;margin-top:12px">
      <div class="panel"><header>Measurement import <span class="sub">optional REW / text export</span></header><div class="body"><div class="form">
        <div class="f"><label>RT60 per octave band (63 · 125 · 250 · 500 · 1k · 2k · 4k Hz) — one per line or comma separated</label>
          <textarea data-room-import="rt60" placeholder="0.62&#10;0.71&#10;0.58&#10;0.52&#10;0.47&#10;0.41&#10;0.35">${h(imp.rt60)}</textarea></div>
        <div class="inline-row"><button class="btn small" data-act="room-parse-rt60">Parse RT60</button><span class="small muted">${imp.rt60Parsed && imp.rt60Parsed.length ? 'PARSED: ' + imp.rt60Parsed.map((v) => Number(v).toFixed(2)).join(', ') : 'nothing parsed yet'}</span></div>
        <div class="f"><label>Frequency response (Hz, dB SPL per line)</label>
          <textarea data-room-import="response" placeholder="100, 78.2&#10;200, 80.1&#10;1000, 82.0">${h(imp.response)}</textarea></div>
        <div class="inline-row"><button class="btn small" data-act="room-parse-response">Parse response</button><span class="small muted">${imp.responseParsed && imp.responseParsed.length ? 'PARSED: ' + imp.responseParsed.length + ' points' : 'nothing parsed yet'}</span></div>
        <div class="inline-row">
          <button class="btn small primary" data-act="room-run">Save & run diagnosis</button>
          <button class="btn small" data-act="room-use-measurement" ${imp.rt60Parsed && imp.rt60Parsed.length ? '' : 'disabled'}>Include parsed measurement in next run</button>
          <button class="btn small" data-act="room-clear-measurement">Use Sabine estimate only</button>
        </div>
        <div class="hint">Measurement source currently stored: ${S.room.measurement ? h(S.room.measurement.source || 'imported') : 'none — Sabine estimate from surfaces'}</div>
      </div></div></div>

      <div class="panel"><header>Venues <span class="sub">each room is its own saved row</span></header><div class="body"><div class="form">
        <div class="row"><div class="f"><label>Save current as venue name</label><input type="text" value="${h(MM.roomSaveName || '')}" data-room-field="roomSaveName" placeholder="e.g. Beverly UMC sanctuary" /></div>
          <div class="f" style="max-width:120px"><label>&nbsp;</label><button class="btn small good" data-act="room-save-venue" style="width:100%">Save venue</button></div></div>
        <div class="f"><label>Notes</label><input type="text" value="${h(MM.roomSaveNotes || '')}" data-room-field="roomSaveNotes" placeholder="Optional notes about this room" /></div>
        <hr class="sep" />
        ${venues.length ? venues.map((v) => `<div class="inline-row" style="justify-content:space-between;padding:5px 0;border-bottom:1px solid var(--line-soft)">
            <span><b>${h(v.name)}</b> <span class="tiny faint">· ${h(v.notes || '')} · updated ${MM.fmtDateTime(v.updatedMs)}</span></span>
            <span><button class="btn small" data-act="room-load-venue" data-name="${h(v.name)}">Load</button> <button class="btn small danger" data-act="room-delete-venue" data-name="${h(v.name)}">Delete</button></span>
          </div>`).join('') : '<div class="empty">No saved venues yet. Save the current room to reuse it for a different room without assuming settings transfer.</div>'}
      </div></div></div></div>`;

    // Diagnosis results
    body += `<div class="panel" style="margin-top:12px"><header>Diagnosis <span class="sub">${view ? 'live result from the room module' : 'not run yet'}</span></header><div class="body">`;
    if (!view) {
      body += `<div class="empty"><b>No diagnosis yet.</b> Fill in the room geometry, surfaces and loudspeaker positions, then press <b>Save &amp; run diagnosis</b>.</div>`;
    } else {
      const dg = view.diagnosis;
      body += `<div class="grid cols-4" style="gap:10px;margin-bottom:10px">
        <div class="stat"><div class="label">Sabine RT60</div><div class="value">${dg.sabineRt60S.toFixed(2)}<small> s</small></div><div class="hint">from surfaces &amp; volume</div></div>
        <div class="stat"><div class="label">RT60 used</div><div class="value ${view.rt60InTarget ? 'good' : 'warning'}">${dg.rt60UsedS.toFixed(2)}<small> s</small></div><div class="hint">target ${view.targetRt60S[0].toFixed(2)}–${view.targetRt60S[1].toFixed(2)} s · ${h(dg.measurementSource)}</div></div>
        <div class="stat"><div class="label">Schroeder frequency</div><div class="value">${Math.round(dg.schroederHz)}<small> Hz</small></div><div class="hint">room-dominated below this</div></div>
        <div class="stat"><div class="label">Volume / absorption</div><div class="value">${Math.round(dg.volumeM3)}<small> m³</small></div><div class="hint">${view.absorptionM2.toFixed(1)} m² sabins · floor ${Math.round(view.surfaceAreasM2[0])} / ceiling ${Math.round(view.surfaceAreasM2[1])} / walls ${Math.round(view.surfaceAreasM2[2])} m²</div></div>
      </div>
      <div class="grid cols-2" style="gap:12px">
        <div>
          <div class="small muted" style="margin-bottom:4px">Room modes below ${Math.round(Math.min(dg.schroederHz, 300))} Hz · ${view.modeCount} modes (axial red · tangential orange · oblique blue)</div>
          <canvas class="viz" id="room-modes" data-h="210"></canvas>
          <div class="tiny faint" style="margin-top:4px">${view.tightestModeGapHz ? `Closest mode spacing: ${view.tightestModeGapHz[0].toFixed(1)} Hz and ${view.tightestModeGapHz[1].toFixed(1)} Hz (${(view.tightestModeGapHz[1] - view.tightestModeGapHz[0]).toFixed(1)} Hz apart)` : 'Mode spacing: no adjacent pair found'}</div>
        </div>
        <div>
          <div class="small muted" style="margin-bottom:4px">Lowest modes (band-limited to Schroeder region)</div>
          <div class="table-scroll" style="max-height:190px"><table class="tbl"><thead><tr><th>Hz</th><th>Kind</th><th>Order (nx, ny, nz)</th><th>Weight</th></tr></thead><tbody>
          ${view.modes.slice(0, 24).map((m) => `<tr><td class="mono">${m.frequencyHz.toFixed(1)}</td><td><span class="tag ${m.kind === 'axial' ? 'red' : m.kind === 'tangential' ? 'orange' : 'blue'}">${h(m.kind)}</span></td><td class="mono">(${m.nx}, ${m.ny}, ${m.nz})</td><td class="mono">${Number(m.weight).toFixed(2)}</td></tr>`).join('')}
          </tbody></table></div>
        </div>
      </div>
      <hr class="sep" />
      <div class="small muted" style="margin-bottom:6px">Findings — ${dg.issues.length} issue(s), tagged by domain</div>`;
      if (!dg.issues.length) body += `<div class="empty">No issues flagged by the room module for this configuration.</div>`;
      for (const i of dg.issues) {
        const sev = String(i.severity).toLowerCase();
        body += `<div class="issue ${sev}" style="margin-bottom:7px">
          <div class="t">${h(i.title)} <span class="tag blue">${h(i.domain)}</span><span class="tag ${sev === 'critical' || sev === 'warning' ? 'orange' : sev === 'attention' ? 'yellow' : 'blue'}">${h(i.severity)}</span><span class="tiny faint">confidence ${(i.confidence * 100).toFixed(0)}%</span></div>
          <div class="d">${h(i.detail)}</div>
          <div class="m">Measured: ${h(i.measurement)}</div>
          <div class="r">Recommendation: ${h(i.recommendation)}</div>
        </div>`;
      }
    }
    body += `</div></div>`;
    return page('Room Tuning', 'Room · PA · mic placement · separate from channel EQ', body,
      `<button class="btn small primary" data-act="room-run">Save & run diagnosis</button>`);
  };

  // ---- 8. Scenes & Profiles ------------------------------------------------
  R.scenes = function () {
    const S = MM.S;
    const scenes = S.scenes.saved || [];
    const profiles = S.profiles || [];
    if (!MM.sceneName) MM.sceneName = '';
    if (!MM.profileDraft) MM.profileDraft = { channel: MM.selectedChannel || 1, name: '', role: 'Unknown', processing: '{\n  "notes": "starting-point processing"\n}', locked: false };
    const pd = MM.profileDraft;
    let body = `<div class="grid cols-2" style="gap:12px">
      <div class="panel"><header>Console scene <span class="sub">read from console</span></header><div class="body">
        <div class="inline-row"><span class="tag blue">Scene ${S.scenes.consoleScene}</span><span class="small">${h(S.scenes.consoleSceneName || '—')}</span></div>
        <div class="hint" style="margin:8px 0">Scene recall on the X32 itself is not triggered from MixMaster; use the console's scene buttons. MixMaster snapshots let you save and re-push the typed parameter surface below.</div>
        <div class="inline-row"><input class="field" style="flex:1" type="text" placeholder="Snapshot name (e.g. Sunday 9am)" value="${h(MM.sceneName)}" data-field="sceneName" /><button class="btn small primary" data-act="save-scene">Save console snapshot</button></div>
      </div></div>
      <div class="panel"><header>Saved snapshots <span class="sub">${scenes.length}</span></header><div class="body flush">
        <div class="table-scroll" style="max-height:300px"><table class="tbl"><thead><tr><th>#</th><th>Name</th><th>Saved</th><th>Size</th><th></th></tr></thead><tbody>
        ${scenes.length ? scenes.map((s) => `<tr><td class="mono">${s.id}</td><td>${h(s.name)}</td><td class="mono small">${MM.fmtDateTime(s.createdMs)}</td><td class="mono small">${(s.sizeBytes / 1024).toFixed(1)} kB</td>
          <td class="nowrap"><button class="btn small" data-act="restore-scene" data-id="${s.id}" title="Writes faders, master, HPF, EQ, compressor threshold/ratio and active send levels — each safety-checked">Restore</button> <button class="btn small danger" data-act="delete-scene" data-id="${s.id}">Delete</button></td></tr>`).join('')
          : `<tr><td colspan="5"><div class="empty">No saved snapshots. Save the current console state to keep a reference mix.</div></td></tr>`}
        </tbody></table></div>
      </div></div></div>`;

    body += `<div class="panel" style="margin-top:12px"><header>Channel profiles <span class="sub">starting points by channel type</span></header><div class="body">
      <div class="grid cols-2" style="gap:12px">
        <div class="form">
          <div class="row">
            <div class="f"><label>Channel</label><select data-profile="channel">${(S.console.channels || []).map((c) => `<option value="${c.state.index}" ${Number(pd.channel) === c.state.index ? 'selected' : ''}>${String(c.state.index).padStart(2, '0')} · ${h(c.state.name)}</option>`).join('')}</select></div>
            <div class="f"><label>Role</label><select data-profile="role">${['Kick', 'Snare', 'Toms', 'Overheads', 'Bass', 'Vocal', 'Backing vocal', 'Speech', 'Guitar', 'Acoustic guitar', 'Electric guitar', 'Keys', 'Piano', 'Hat', 'Percussion', 'Playback', 'Ambient mic', 'Other instrument', 'Unknown'].map((r) => `<option ${pd.role === r ? 'selected' : ''}>${r}</option>`).join('')}</select></div>
          </div>
          <div class="f"><label>Profile name</label><input type="text" value="${h(pd.name)}" data-profile="name" placeholder="e.g. Lead vocal — dynamic handheld" /></div>
          <div class="f"><label>Processing notes (JSON)</label><textarea data-profile="processing">${h(pd.processing)}</textarea></div>
          <div class="check"><input type="checkbox" ${pd.locked ? 'checked' : ''} data-profile="locked" /><label>Locked — AI should not adjust this channel</label></div>
          <div class="inline-row"><button class="btn small primary" data-act="save-profile">Save profile</button><span class="small muted">${pd.savedMsg ? h(pd.savedMsg) : 'Profiles store starting-point processing and a pinned role; they do not auto-write the console.'}</span></div>
        </div>
        <div class="table-scroll" style="max-height:360px"><table class="tbl"><thead><tr><th>Ch</th><th>Name</th><th>Role</th><th>Locked</th><th>Updated</th><th></th></tr></thead><tbody>
          ${profiles.length ? profiles.map((p) => `<tr><td class="mono">${String(p.channel).padStart(2, '0')}</td><td>${h(p.name)}</td><td>${h(p.role)}</td><td>${p.locked ? '<span class="tag yellow">locked</span>' : '<span class="tag grey">no</span>'}</td><td class="mono small">${MM.fmtDateTime(p.updatedMs)}</td>
            <td class="nowrap"><button class="btn small" data-act="edit-profile" data-ch="${p.channel}">Edit</button> <button class="btn small danger" data-act="delete-profile" data-ch="${p.channel}">Delete</button></td></tr>`).join('')
            : `<tr><td colspan="6"><div class="empty">No channel profiles saved yet.</div></td></tr>`}
        </tbody></table></div>
      </div>
    </div></div>`;
    const sp = S.singerProfiles || { profiles: [], undos: [] };
    if (!MM.singerDraft) MM.singerDraft = { name: '', role: 'Vocal', sourceChannel: MM.selectedChannel || 1, target: MM.selectedChannel || 1, includePreamp: false, includeMix: false };
    const sd = MM.singerDraft;
    const chOpts = (sel) => (S.console.channels || []).map((c) => `<option value="${c.state.index}" ${Number(sel) === c.state.index ? 'selected' : ''}>${String(c.state.index).padStart(2, '0')} · ${h(c.state.name)}</option>`).join('');
    body = body.replace('<header>Channel profiles <span class="sub">starting points by channel type</span></header>', '<header>Channel notes <span class="sub">starting-point text notes by channel</span></header>');
    body += `<div class="panel" style="margin-top:12px"><header>Singer profiles <span class="sub">snapshot the full channel sound and apply it to another channel</span></header><div class="body">
      <div class="grid cols-2" style="gap:12px">
        <div class="form">
          <div class="row">
            <div class="f"><label>Capture from</label><select data-singer="sourceChannel">${chOpts(sd.sourceChannel)}</select></div>
            <div class="f"><label>Target channel</label><select data-singer="target">${chOpts(sd.target)}</select></div>
          </div>
          <div class="row">
            <div class="f"><label>Profile name</label><input type="text" data-singer="name" value="${h(sd.name)}" placeholder="e.g. TJ vocal" /></div>
            <div class="f"><label>Role</label><input type="text" data-singer="role" value="${h(sd.role)}" placeholder="Vocal" /></div>
          </div>
          <div class="check"><input type="checkbox" data-singer="includePreamp" ${sd.includePreamp ? 'checked' : ''} /><label>Include preamp gain and trim</label></div>
          <div class="check"><input type="checkbox" data-singer="includeMix" ${sd.includeMix ? 'checked' : ''} /><label>Include fader, pan and mute</label></div>
          <div class="inline-row"><button class="btn small primary" data-act="capture-singer">Capture from console</button><span class="small muted">Captures phase, HPF, EQ, gate, compressor, sends with pre/post taps and insert state. Never captures phantom power, input source, name or colour.</span></div>
        </div>
        <div>
          <div class="table-scroll" style="max-height:240px"><table class="tbl"><thead><tr><th>Name</th><th>Role</th><th>From</th><th>Updated</th><th></th></tr></thead><tbody>
          ${(sp.profiles || []).length ? sp.profiles.map((p) => `<tr><td>${h(p.name)}</td><td>${h(p.role)}</td><td class="mono">${String(p.sourceChannel || p.source_channel || 0).padStart(2, '0')}</td><td class="mono small">${MM.fmtDateTime(p.updatedMs || p.updated_ms || 0)}</td>
            <td class="nowrap"><button class="btn small primary" data-act="apply-singer" data-id="${p.id}">Apply → ch ${String(sd.target).padStart(2, '0')}</button> <button class="btn small danger" data-act="delete-singer" data-id="${p.id}">Delete</button></td></tr>`).join('')
            : `<tr><td colspan="5"><div class="empty">No singer profiles saved. Capture one from a channel you already like.</div></td></tr>`}
          </tbody></table></div>
          <div class="table-scroll" style="max-height:150px;margin-top:8px"><table class="tbl"><thead><tr><th>Last applied on</th><th>Profile</th><th>Applied</th><th></th></tr></thead><tbody>
          ${(sp.undos || []).length ? sp.undos.map((u) => `<tr><td class="mono">Ch ${String(u.channel).padStart(2, '0')}</td><td>${h(u.profileName || u.profile_name)}</td><td class="mono small">${MM.fmtDateTime(u.appliedMs || u.applied_ms || 0)}</td>
            <td><button class="btn small" data-act="undo-singer" data-ch="${u.channel}">Undo</button></td></tr>`).join('')
            : `<tr><td colspan="4"><div class="empty">No profile applications to undo.</div></td></tr>`}
          </tbody></table></div>
        </div>
      </div>
    </div></div>`;
    return page('Scenes & Profiles', 'Console snapshots, channel notes and singer profiles', body, '');
  };

  // ---- 9. History ----------------------------------------------------------
  R.history = function () {
    const S = MM.S;
    const hist = S.history || { adjustments: [], ruleStats: [], events: [] };
    const f = MM.filter;
    const rows = (hist.adjustments || []).filter((x) =>
      (!f.historyChannel || String(x.channel) === String(f.historyChannel)) &&
      (!f.historyRule || x.rule === f.historyRule));
    const rules = Array.from(new Set((hist.adjustments || []).map((x) => x.rule).concat((hist.ruleStats || []).map((r) => r.rule)))).sort();
    let body = `<div class="panel"><header>Adjustment journal <span class="sub">${rows.length} of ${(hist.adjustments || []).length}</span>
      <span class="right"><button class="btn small" data-act="export-history">Export CSV</button></span></header>
      <div class="body" style="padding:8px 10px">
        <div class="inline-row">
          <label class="small muted">Channel</label>
          <select class="field" style="width:auto" data-filter="historyChannel"><option value="">All</option>${(S.console.channels || []).map((c) => `<option value="${c.state.index}" ${String(f.historyChannel) === String(c.state.index) ? 'selected' : ''}>${String(c.state.index).padStart(2, '0')} ${h(c.state.name)}</option>`).join('')}</select>
          <label class="small muted">Rule</label>
          <select class="field" style="width:auto" data-filter="historyRule"><option value="">All</option>${rules.map((r) => `<option ${f.historyRule === r ? 'selected' : ''}>${h(r)}</option>`).join('')}</select>
        </div>
      </div>
      <div class="table-scroll" style="max-height:420px"><table class="tbl"><thead><tr><th>Time</th><th>Ch</th><th>Rule</th><th>Change</th><th>Risk</th><th>Verification</th><th>Status</th></tr></thead><tbody>`;
    if (!rows.length) body += `<tr><td colspan="7"><div class="empty">No journaled adjustments match these filters.</div></td></tr>`;
    for (const x of rows) {
      const adj = x.adjustment || {};
      const kind = adj.param ? (adj.param.kind || JSON.stringify(adj.param)) : '?';
      const ch = adj.param && adj.param.channel ? adj.param.channel : x.channel;
      body += `<tr>
        <td class="mono small nowrap">${MM.fmtDateTime(x.appliedMs)}</td>
        <td class="mono">${ch != null ? String(ch).padStart(2, '0') : '—'}</td>
        <td><span class="tag">${h(x.rule)}</span></td>
        <td class="mono small">${h(kind)} ${MM.fmtDb(adj.from, 2)} → ${MM.fmtDb(adj.to, 2)}<div class="tiny faint">${h(adj.reason || '')}</div></td>
        <td><span class="tag ${adj.risk === 'high' ? 'red' : adj.risk === 'medium' ? 'orange' : 'blue'}">${h(adj.risk || '—')}</span></td>
        <td class="small">${x.verification ? `${x.verification.success ? '<span class="good">✓ verified</span>' : '<span class="orange">✗ not verified</span>'}<div class="tiny faint">${h(x.verification.note || '')}</div>` : '<span class="faint">—</span>'}</td>
        <td>${x.reverted ? '<span class="tag red">reverted</span>' : '<span class="tag green">active</span>'}</td>
      </tr>`;
    }
    body += `</tbody></table></div></div>`;

    body += `<div class="grid cols-2" style="gap:12px;margin-top:12px">
      <div class="panel"><header>Rule statistics</header><div class="body flush"><table class="tbl"><thead><tr><th>Rule</th><th>Applied</th><th>Verified</th><th>Successful</th></tr></thead><tbody>
      ${(hist.ruleStats || []).length ? (hist.ruleStats || []).map((r) => `<tr><td><span class="tag">${h(r.rule)}</span></td><td class="mono">${r.applied ?? 0}</td><td class="mono good">${r.verified ?? 0}</td><td class="mono">${r.successes ?? 0}</td></tr>`).join('') : `<tr><td colspan="4"><div class="empty">No rule has been applied yet.</div></td></tr>`}
      </tbody></table></div></div>
      <div class="panel"><header>Event log <span class="sub">${(hist.events || []).length} recent</span></header><div class="body"><div class="feed" style="max-height:360px">
      ${(hist.events || []).length ? hist.events.map((e) => `<div class="item"><span class="t">${MM.fmtDateTime(e.tsMs).slice(11)}</span><span class="lvl ${h(e.level)}">${h(e.category)}</span><span class="msg">${h(e.message)}</span></div>`).join('') : '<div class="empty">No events recorded.</div>'}
      </div></div></div>
    </div>`;
    return page('History', 'Every adjustment, verification and revert is journaled', body, '');
  };

  // ---- 10. Settings --------------------------------------------------------
  R.settings = function () {
    const S = MM.S;
    if (!MM.connDraft) MM.connDraft = { host: S.link.host || '127.0.0.1', port: S.link.port || 10023, sim: !!S.sim };
    if (!MM.captureDraft) MM.captureDraft = { device: '', channels: 16, useMainLr: false, lrL: 31, lrR: 32 };
    if (!MM.reasonDraft) MM.reasonDraft = Object.assign({}, S.reasoning);
    if (!MM.backupPath) MM.backupPath = (S.settings.dbPath && S.settings.dbPath !== ':memory:' ? S.settings.dbPath.replace(/\.db$/, '') + '-backup.db' : '');
    const c = MM.connDraft, cap = MM.captureDraft, r = MM.reasonDraft;
    const devices = MM.captureDevices || null;
    const capOn = S.capture && S.capture.active;

    let body = `<div class="grid cols-2" style="gap:12px">
      <div class="panel"><header>Console connection <span class="right"><span class="tag ${S.link.connected ? (S.sim ? 'yellow' : 'green') : 'grey'}">${S.link.connected ? (S.sim ? 'SIMULATOR' : 'connected') : 'disconnected'}</span></span></header><div class="body"><div class="form">
        <div class="row">
          <div class="f" style="flex:2"><label>X32 IP address / host</label><input type="text" value="${h(c.host)}" data-conn="host" placeholder="192.168.0.7" /></div>
          <div class="f" style="max-width:110px"><label>UDP port</label><input type="number" value="${c.port}" data-conn="port" /></div>
        </div>
        <div class="check"><input type="checkbox" ${c.sim ? 'checked' : ''} data-conn="sim" /><label>Connect to simulator (test only — clearly labelled; not physical hardware)</label></div>
        <div class="inline-row">
          <button class="btn primary" data-act="connect">${S.link.connected ? 'Reconnect' : 'Connect'}</button>
          <button class="btn" data-act="disconnect" ${S.link.connected ? '' : 'disabled'}>Disconnect</button>
          <span class="small muted">${S.link.stats ? `queries ${S.link.stats.queries} · sets ${S.link.stats.sets} · updates ${S.link.stats.updates} · errors ${S.link.stats.errors}` : ''}</span>
        </div>
        ${S.link.error ? `<div class="hint-banner red">${h(S.link.error)}</div>` : ''}
        <div class="hint">UDP OSC to a real X32 must be reachable on the LAN. The simulator speaks the same OSC dialect on a local UDP port for testing without hardware.</div>
      </div></div></div>

      <div class="panel"><header>Audio capture <span class="sub">optional — OSC meters need no capture</span><span class="right"><span class="tag ${capOn ? 'green' : 'grey'}">${capOn ? 'CAPTURING' : 'off'}</span></span></header><div class="body"><div class="form">
        <div class="f"><label>Input device</label><select data-cap="device"><option value="">Default input device</option>${(devices || []).map((d) => `<option value="${h(d.name)}" ${cap.device === d.name ? 'selected' : ''}>${h(d.name)} · ${d.inputChannels} ch · ${d.defaultSampleRate} Hz${d.looksLikeX32Usb ? ' · looks like X32 USB' : ''}${d.isDefault ? ' · system default' : ''}</option>`).join('')}</select></div>
        <div class="inline-row"><button class="btn small" data-act="list-devices">Refresh devices</button><span class="small muted">${devices ? devices.length + ' input device(s) found on this machine' : 'Not scanned yet'}</span></div>
        ${devices && !devices.length ? '<div class="hint-banner">No input devices visible to this session (check ALSA/PulseAudio routing of the X32 USB card).</div>' : ''}
        ${MM.deviceError ? `<div class="hint-banner red">${h(MM.deviceError)}</div>` : ''}
        <div class="row">
          <div class="f"><label>Console strips mapped from device channels 1..N</label><input type="number" min="1" max="32" value="${cap.channels}" data-cap="channels" /></div>
          <div class="f" style="display:flex;align-items:end"><label class="check" style="margin-bottom:5px"><input type="checkbox" ${cap.useMainLr ? 'checked' : ''} data-cap="useMainLr" /> <span>Main LR is on two card channels (device index, 0-based)</span></label></div>
        </div>
        <div class="row">
          <div class="f"><label>Main L device channel</label><input type="number" min="0" max="63" value="${cap.lrL}" data-cap="lrL" ${cap.useMainLr ? '' : 'disabled'} /></div>
          <div class="f"><label>Main R device channel</label><input type="number" min="0" max="63" value="${cap.lrR}" data-cap="lrR" ${cap.useMainLr ? '' : 'disabled'} /></div>
        </div>
        <div class="inline-row">
          <button class="btn primary" data-act="start-capture" ${capOn ? 'disabled' : ''}>Start capture</button>
          <button class="btn" data-act="stop-capture" ${capOn ? '' : 'disabled'}>Stop capture</button>
          ${capOn && S.capture.health ? `<span class="small muted">${h(S.capture.health.deviceName)} · ${S.capture.health.sampleRate} Hz · ${S.capture.health.deviceChannels} ch device · ${S.capture.health.mappedChannels} mapped · ${S.capture.health.blocks} blocks · ${S.capture.health.droppedBlocks} dropped${S.capture.health.streamError ? ' · <span class="bad">stream error</span>' : ''}</span>` : ''}
        </div>
        <div class="hint">Optional. Level, crest and clipping analysis works from the console's OSC <span class="mono">/meters</span> with nothing enabled here. Capture (e.g. an X32 USB card) is only needed for spectral analysis. No synthesized audio exists in the capture path: if the device is unavailable, capture fails with an error and the UI shows no measurements.</div>
      </div></div></div>
    </div>`;

    body += `<div class="panel" style="margin-top:12px"><header>Reasoning layer <span class="sub">§10 Layer 4 — advisory only, never in the audio loop</span><span class="right"><span class="tag ${r.enabled ? 'blue' : 'grey'}">${r.enabled ? 'enabled' : 'disabled'}</span></span></header><div class="body"><div class="form">
      <div class="check"><input type="checkbox" ${r.enabled ? 'checked' : ''} data-reason="enabled" /><label>Allow outbound model calls (the model may only rank existing recommendation IDs and explain them)</label></div>
      <div class="row">
        <div class="f" style="flex:2"><label>Endpoint (OpenAI-compatible chat completions)</label><input type="text" value="${h(r.endpoint)}" data-reason="endpoint" /></div>
        <div class="f"><label>Model</label><input type="text" value="${h(r.model)}" data-reason="model" /></div>
      </div>
      <div class="row">
        <div class="f"><label>API key env var name (never the key itself)</label><input type="text" value="${h(r.apiKeyEnv)}" data-reason="apiKeyEnv" /></div>
        <div class="f"><label>Timeout (s)</label><input type="number" min="1" max="120" value="${r.timeoutS}" data-reason="timeoutS" /></div>
        <div class="f"><label>Max priorities</label><input type="number" min="1" max="10" value="${r.maxPriorities}" data-reason="maxPriorities" /></div>
        <div class="f"><label>Temperature</label><input type="number" step="0.1" min="0" max="2" value="${r.temperature}" data-reason="temperature" /></div>
      </div>
      <div class="check"><input type="checkbox" ${r.jsonMode ? 'checked' : ''} data-reason="jsonMode" /><label>Request JSON output (response_format = json_object)</label></div>
      <div class="inline-row"><button class="btn small primary" data-act="save-reasoning">Save reasoning config</button><span class="small muted">http:// endpoints use a direct TCP request; https:// endpoints use the curl binary with the bearer header passed on stdin (never in argv). The key is read from the environment variable at call time.</span></div>
      <div class="hint">Stored configuration persists in SQLite settings. Keys are never written to the database.</div>
    </div></div></div>`;

    body += `<div class="grid cols-2" style="gap:12px;margin-top:12px">
      <div class="panel"><header>Data & backup</header><div class="body"><div class="form">
        <div class="kv"><dt>Database</dt><dd class="mono tiny">${h(S.settings.dbPath)}</dd><dt>Cycles run</dt><dd>${S.settings.cycleCount}</dd><dt>Last cycle</dt><dd>${S.settings.lastCycleMs ? MM.fmtDateTime(S.settings.lastCycleMs) : '—'}</dd></div>
        <hr class="sep" />
        <div class="f"><label>Backup database to path</label><input type="text" value="${h(MM.backupPath)}" data-field="backupPath" placeholder="/home/user/mixmaster-backup.db" /></div>
        <div class="inline-row"><button class="btn small" data-act="backup">Backup now</button><span class="small muted">Creates a consistent copy of the SQLite database (journal, profiles, venues, scenes, settings).</span></div>
      </div></div></div>

      <div class="panel"><header>Operator notes & shortcuts</header><div class="body"><div class="form">
        <div class="f"><label>Operator notes (stored with settings)</label><textarea data-field="operatorNotes" placeholder="Gain structure notes, venue reminders, team contacts…">${h((S.settings.stored && S.settings.stored.operatorNotes) || '')}</textarea></div>
        <div class="inline-row"><button class="btn small primary" data-act="save-settings">Save settings</button></div>
        <hr class="sep" />
        <div class="small muted">Keyboard shortcuts</div>
        <div class="tiny" style="display:grid;grid-template-columns:auto 1fr;gap:3px 10px;margin-top:5px">
          <span class="mono">1 … 9 / 0</span><span>Jump to view 1–10</span>
          <span class="mono">← / →</span><span>Select previous / next channel</span>
          <span class="mono">M</span><span>Mute / unmute selected channel</span>
          <span class="mono">L</span><span>Toggle Live performance interface</span>
          <span class="mono">Esc</span><span>Leave Live performance interface</span>
        </div>
        <hr class="sep" />
        <div class="hint">Safety model: phantom power, input routing, output routing, clock and firmware are not representable as parameters in MixMaster and can never be sent. Every change is a typed parameter within a safe range, checked by the safety controller and journaled with its previous value for undo.</div>
      </div></div></div>
    </div>`;

    body += `<div class="panel" style="margin-top:12px"><header>About & validation status</header><div class="body small">
      <div class="grid cols-2" style="gap:12px">
        <div><b>MixMaster AI 0.1.4</b> — autonomous AI live-sound engineer for the Behringer X32.<br><span class="muted">Modes: Monitor only · Assisted · Autonomous · Sound check · Live performance · Emergency protection.</span></div>
        <div><span class="tag ${S.link.connected && !S.sim ? 'green' : 'yellow'}">${S.link.connected && !S.sim ? 'physical console connected' : 'no physical X32 connected'}</span><br><span class="muted">Hardware validation status: see docs/TESTING.md and PROJECT_STATUS.md. Simulator runs are labelled "Simulator" throughout the UI and are never presented as physical-console results.</span></div>
      </div>
    </div></div>`;
    return page('Settings', 'Connection, optional audio capture, reasoning layer, data', body, '');
  };

  // ---- Live performance interface -----------------------------------------
  R.liveOverlay = function () {
    const S = MM.S;
    if (!S) return '';
    const cap = S.capture;
    const capOn = MM.hasLevels(S);
    const st = S.stereo;
    const chans = (S.console.channels || []).filter((c) => c.analysis && c.analysis.active);
    const vocal = chans.find((c) => c.role === 'vocal');
    const instruments = chans.filter((c) => c.role !== 'vocal').sort((a, b) => b.analysis.rmsDb - a.analysis.rmsDb).slice(0, 8);
    // alerts from measured values only
    const alerts = [];
    if (S.link.error) alerts.push({ cls: 'red', text: 'Console write error: ' + S.link.error });
    for (const c of chans) {
      const a = c.analysis;
      if (a.clipping) alerts.push({ cls: 'red', text: `CLIPPING — ${c.state.name} (ch ${c.state.index}) peak ${MM.fmtDbUnit(a.peakDb)}` });
      if (a.feedback && a.feedback.some((f) => f.confidence >= 0.4)) {
        const f = a.feedback.reduce((m, x) => x.confidence > m.confidence ? x : m, a.feedback[0]);
        alerts.push({ cls: 'red', text: `FEEDBACK RISK — ${c.state.name}: ${Math.round(f.freqHz)} Hz (${Math.round(f.confidence * 100)}% confidence)` });
      }
    }
    if (st && st.clipping) alerts.push({ cls: 'red', text: 'MAIN LR CLIPPING — reduce master level' });
    if (S.mode === 'emergencyProtection') alerts.unshift({ cls: 'red', text: 'EMERGENCY PROTECTION ACTIVE — automated changes and operator writes are under emergency policy.' });
    if (!capOn) alerts.push({ cls: 'orange', text: 'No levels — meters are blank, not simulated.' });
    else if (cap && cap.active && cap.health && !cap.health.receiving && !MM.meterOnly(S)) alerts.push({ cls: 'orange', text: 'Capture device open but no audio callbacks in the last 2 s.' });
    if (!alerts.length) alerts.push({ cls: 'green', text: 'No clipping or feedback risk measured in the current window.' });

    const bigMeter = (label, db, extra) => `<div class="live-bigmeter" title="${MM.fmtDbUnit(db)}"><div class="fill" style="width:${db != null && isFinite(db) ? MM.dbPct(db) : 0}%"></div><span class="lbl">${h(label)} ${db != null && isFinite(db) ? MM.fmtDb(db, 1) + ' dB' : '—'}${extra || ''}</span></div>`;

    let html = `<div class="live-overlay">
      <header>
        <h1>Live Performance</h1>
        <span class="tag ${S.link.connected ? 'green' : 'red'}">${S.link.connected ? (S.sim ? 'SIMULATOR' : 'X32 connected') : 'NO CONSOLE'}</span>
        <span class="tag ${S.mode === 'emergencyProtection' ? 'red' : 'blue'}">mode: ${h(MM.modeLabel(S.mode))}</span>
        <span class="tag ${capOn ? 'green' : 'grey'}">${capOn ? (cap && cap.active ? 'capture live' : 'OSC meters') : 'no levels'}</span>
        <span class="spacer"></span>
        <button class="btn" data-act="cycle">Run cycle</button>
        <button class="btn" data-act="undo">Undo last AI change</button>
        <button class="btn live" data-act="live-toggle">Leave Live (Esc)</button>
      </header>
      <div class="live-grid">
        <div class="live-main-meters">
          <div class="panel"><header>Main LR</header><div class="body">
            ${st ? bigMeter('L', st.lRmsDb) + bigMeter('R', st.rRmsDb) + `<div class="tiny faint" style="margin-top:6px">corr ${st.correlation.toFixed(2)} · width ${st.widthPct.toFixed(0)}% · balance ${MM.fmtDb(st.balanceDb)} dB</div>`
              : `<div class="empty small">${MM.meterOnly(S) ? 'Main LR stereo meters need optional audio capture. Channel levels above come from console OSC /meters.' : 'Main LR not mapped into capture. Route Main LR to two card channels and map them in Settings → Audio capture (optional).'}</div>`}
          </div></div>
          <div class="panel" style="flex:1"><header>Lead vocal ${vocal ? '· ' + h(vocal.state.name) : ''}</header><div class="body">
            ${vocal ? bigMeter(vocal.state.name, vocal.analysis.rmsDb) + `<div class="tiny faint" style="margin-top:6px">RMS ${MM.fmtDbUnit(vocal.analysis.rmsDb)} · peak ${MM.fmtDbUnit(vocal.analysis.peakDb)} · crest ${vocal.analysis.crestDb.toFixed(1)} dB${vocal.analysis.feedback.length ? ' · <span class="bad">feedback peak ' + Math.round(vocal.analysis.feedback[0].freqHz) + ' Hz</span>' : ''}</div>` : `<div class="empty small">${capOn ? 'No active channel classified as Vocal.' : 'No levels.'}</div>`}
          </div></div>
          <div class="panel"><header>Instruments <span class="sub">loudest active</span></header><div class="body">
            ${instruments.length ? instruments.map((c) => `<div class="live-channel-row"><span class="nm">${h(c.state.name)} <span class="tiny faint">${h(MM.roleLabel(c.role))}</span></span><div class="meter horiz"><div class="lvl ${MM.levelClass(c.analysis.rmsDb)}" style="width:${MM.dbPct(c.analysis.rmsDb)}%"></div><div class="peak" style="left:${MM.dbPct(c.analysis.peakDb)}%"></div></div><span class="db">${MM.fmtDb(c.analysis.rmsDb)}</span></div>`).join('') : `<div class="empty small">${capOn ? 'No active instrument channels.' : 'No levels.'}</div>`}
          </div></div>
        </div>

        <div style="display:flex;flex-direction:column;gap:12px;min-height:0">
          <div class="panel"><header>Alerts <span class="sub">measured clipping / feedback</span></header><div class="body"><div class="live-alerts">
            ${alerts.map((a) => `<div class="alert-big ${a.cls}">${a.cls === 'red' ? '⛔' : a.cls === 'orange' ? '⚠' : a.cls === 'green' ? '✓' : 'ℹ'} <span>${h(a.text)}</span></div>`).join('')}
          </div></div></div>
          <div class="panel" style="flex:1;min-height:0"><header>All channel levels ${MM.manualOverride ? '<span class="tag yellow">manual override — faders live</span>' : ''}</header><div class="body" style="overflow:auto">
            ${capOn ? ((S.console.channels || []).map((c) => {
              const a = c.analysis;
              const on = a && a.active;
              return `<div class="live-channel-row">
                <span class="nm">${String(c.state.index).padStart(2, '0')} ${h(c.state.name)} ${c.state.muted ? '<span class="tag red">M</span>' : ''}</span>
                <div class="meter horiz"><div class="lvl ${on ? MM.levelClass(a.rmsDb) : ''}" style="width:${on ? MM.dbPct(a.rmsDb) : 0}%"></div><div class="peak" style="left:${on ? MM.dbPct(a.peakDb) : 0}%"></div></div>
                <span class="db">${on ? MM.fmtDb(a.rmsDb) : '—'}</span>
              </div>${MM.manualOverride ? `<input type="range" min="-89.5" max="10" step="0.5" value="${c.state.db}" data-act="fader" data-ch="${c.state.index}" style="width:100%;margin-bottom:4px" />` : ''}`;
            }).join('')) : `<div class="empty">No levels yet — channel levels are not shown (no simulated meters).</div>`}
          </div></div>
        </div>

        <div style="display:flex;flex-direction:column;gap:12px;min-height:0">
          <div class="panel" style="flex:1;min-height:0"><header>AI activity</header><div class="body" style="overflow:auto"><div class="feed">
            ${(S.activity || []).slice().reverse().slice(0, 24).map((e) => `<div class="item"><span class="t">${MM.fmtTime(e.tsMs)}</span><span class="lvl ${h(e.level)}">${h(e.category)}</span><span class="msg">${h(e.message)}</span></div>`).join('') || '<div class="empty">No activity.</div>'}
          </div></div></div>
          <div class="panel"><header>Open proposals <span class="sub">${(S.recommendations || []).length}</span></header><div class="body" style="max-height:170px;overflow:auto">
            ${(S.recommendations || []).length ? (S.recommendations || []).slice(0, 4).map((r) => `<div class="small" style="padding:4px 0;border-bottom:1px solid var(--line-soft)"><span class="tag blue">${h(r.rule)}</span> ${h(r.title)}${r.channel ? ' · ch ' + r.channel : ''} <button class="btn small good" data-act="rec-apply" data-id="${h(r.id)}" ${r.canApply ? '' : 'disabled'}>Apply</button></div>`).join('') : '<div class="small muted">No open proposals.</div>'}
          </div></div>
        </div>
      </div>
      <div class="live-foot">
        <button class="btn danger" data-act="emergency-stop" style="font-size:14px;padding:10px 18px;font-weight:700">■ EMERGENCY AI STOP</button>
        ${S.mode === 'emergencyProtection' ? `<button class="btn good" data-act="live-resume" style="font-size:14px;padding:10px 18px">Resume ${h(MM.modeLabel(MM.prevMode || 'assisted'))}</button>` : `<span class="small muted">Puts the console in Emergency protection mode (predefined protective policy) and alerts the operator.</span>`}
        <div class="override">
          <label class="check"><input type="checkbox" ${MM.manualOverride ? 'checked' : ''} data-act="toggle-manual-override" /> <span>Manual override — show channel fader controls</span></label>
        </div>
      </div>
    </div>`;
    return html;
  };
})();
