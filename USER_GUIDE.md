# MixMaster AI — User Guide

## Top bar

- **Link pill** — console IP (green), "Simulator" + gold **SIMULATED CONSOLE** badge when the simulator is used, or red "No console".
- **Audio pill** — "Audio live" (green), "Waiting for audio" (yellow, stream open but no callbacks in 2 s), or "No capture" (grey).
- **Mode** — Monitor only, Assisted mixing, Autonomous mixing, Soundcheck, Live performance, Emergency protection.
- **LIVE** — opens the Live Performance interface.
- **Run cycle** — one observe → analyse → decide → apply → verify pass.
- **Undo** — reverts the last active AI adjustment via its journaled previous value.
- Proposal badge — number of open recommendations.

Without audio capture the UI deliberately shows empty meters and states "No capture"; health scores and channel analyses are hidden rather than simulated.

## Views (keys 1–0)

1. **Overview** — link/capture/mode cards, Mix Health gauge with category findings, problem channels (clipping / feedback risk), top proposals, activity feed, signal chain summary (console version, scene, link stats, capture counters, DB path).
2. **Mixer** — four banks of 8 channel strips + Master. Each strip: channel number, editable name (click), colour, vertical level meter with peak marker, fader with dB readout, mute, select, Gate/Comp/EQ status, active-send dots, solo state (console-reported, read-only). Bank buttons, role filter, horizontal scroll, keyboard shortcuts. Master strip: stereo meters (Main LR mapped into capture), master fader, stereo correlation/width/balance.
3. **Channels** — channel list + detail. Input gain/trim readouts, fader, live 64-band spectrum, AI analysis (role + confidence + basis, band shares, crest/SNR, noise floor, feedback peaks), channel processing (HPF corner; 4-band EQ sliders), **EQ curve** with draggable band handles (drag changes frequency + gain through typed params), A/B compare (store A, store B, switch), compressor threshold/ratio controls, gate readouts, bus/FX send levels (only for enabled sends), recommendations for the channel, channel history.
4. **Buses** — 16 bus strips with fader control, mute/EQ state and which channels feed them; matrix & DCA read-only. Bus meters are not shown because bus audio is not in the capture feed unless routed to the card.
5. **Effects** — FX returns (level, mute, active sends) and the FX send matrix. Effects type/parameter editing is intentionally on the console, outside the typed safety surface.
6. **AI Engineer** — mix analysis categories with measured findings, problem channels, full recommendation cards (rule, channel, detected issue, explanation, proposed typed adjustment with from→to, expected benefit, confidence, risk, Apply/Reject/Undo, blocked reason if the safety controller currently denies it), reasoning-layer panel (Evaluate mix / Deterministic ranking / plan priorities with "leave alone" list and any error), AI activity feed.
7. **Room Tuning** — room geometry, surfaces, capacity, programme, speakers (add/remove), subwoofers, measurement mic, optional RT60/response import, save/load/delete venues, diagnosis: Sabine RT60, RT60 used vs target, Schroeder frequency, volume/absorption/areas, mode chart (axial/tangential/oblique) + mode table, tightest mode gap, domain-tagged findings. Channel EQ is never recommended as a room fix.
8. **Scenes & Profiles** — current console scene (recall stays on the console), save named console snapshots, restore snapshot to console (only faders, master, HPF, EQ, compressor threshold/ratio, active send levels; each value passes safety range checks; result shows written/unchanged/denied counts), delete snapshot; channel profiles (channel, role, name, JSON processing notes, locked flag) with edit/delete.
9. **History** — journal table with channel/rule filters, from→to, risk, verification result/note, reverted state; rule statistics; event log; **Export CSV**.
10. **Settings** — console connection (host/port/simulator flag, connect/disconnect, stats), audio capture (device scan, mapped strips, Main LR mapping, start/stop, health counters), reasoning layer configuration, database path and backup, operator notes, keyboard shortcuts, safety statement, validation status.

## Live Performance interface (L / Esc)

Full-screen, controls on screen (no critical control inside menus):

- **Main LR** meters (L/R, correlation, width, balance) — when Main LR is routed to capture channels; otherwise a clear message.
- **Lead vocal** big meter (first active channel whose role is Vocal) and **Instruments** (loudest active non-vocal channels).
- **Alerts** — measured clipping and feedback-risk channels, Main LR clipping, console write errors, missing capture/no callbacks, or a green all-clear.
- **All channel levels** — every channel with level meter; with **Manual override** ticked, faders appear inline.
- **AI activity** feed and **Open proposals** with Apply.
- **■ EMERGENCY AI STOP** — switches to Emergency protection mode; **Resume <previous mode>** restores the previous mode.
- **Leave Live (Esc)**.

## Modes

| Mode | Behaviour |
|---|---|
| Monitor only | Analyses and reports; no automated writes. |
| Assisted mixing | Proposes adjustments; operator applies/rejects. (Default) |
| Autonomous mixing | Applies proposals within safety limits, up to per-cycle caps, with verification and auto-revert. |
| Soundcheck | Guided pre-show work (eligibility rules per `engine::modes`). |
| Live performance | Small, stability-first changes during the show, within tighter limits. |
| Emergency protection | Protective predefined policy only; operator alert. |

Modes never bypass the safety controller.

## Reasoning layer (optional LLM)

Configure in **Settings → Reasoning layer**: enable, OpenAI-compatible endpoint, model, env var name holding the API key, timeout, max priorities, temperature, JSON mode. Disabled by default — no outbound calls unless enabled and *Evaluate mix* is pressed. The model receives only a read-only text snapshot and may return only a ranked list of existing recommendation IDs with explanations; unknown IDs are dropped and failures fall back to deterministic ranking. `http://` endpoints (Ollama/llama.cpp/vLLM on localhost/LAN) use a direct TCP request; `https://` endpoints use the `curl` binary with the bearer header written to curl's stdin (`-K -`), never argv. The key itself is never stored in the database.

## What MixMaster deliberately cannot change

Phantom power, input routing, output routing, clock, firmware, solo, EQ type/bypass, gate parameters and FX type/parameters are not representable as parameters and can never be sent. If you need those, use the console. Fader moves from the UI are operator changes: they pass absolute range validation, are journaled, and are exempt from AI rate limits; AI-initiated changes additionally pass step/rate/cumulative limits and are verified/reverted automatically.

## Keyboard shortcuts

`1…9, 0` views · `←/→` select channel · `M` mute/unmute selected · `L` toggle Live · `Esc` leave Live. Text inputs suppress shortcuts.

## Data & backup

SQLite lives at `$XDG_DATA_HOME/mixmaster-ai/mixmaster.db` (or `~/.local/share/mixmaster-ai/mixmaster.db`; override with `MIXMASTER_DATA_DIR`). **Settings → Data & backup** writes a consistent copy to a path you choose. The journal, profiles, venues, scenes and settings all live in that database.
