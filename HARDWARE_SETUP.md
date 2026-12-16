# Hardware Setup (Behringer X32 / Midas M32)

> This document is the procedure for real hardware. A physical X32 has **not yet been validated** in this workspace (see PROJECT_STATUS.md); every step below must be performed and recorded before claiming real-world functionality (§25/§27).

## 1. Network

1. Connect the PC running MixMaster AI to the same switch/VLAN as the X32.
2. On the console: **Setup → Network**. Note the IP address (e.g. `192.168.0.7`) and subnet mask. Put the PC on the same subnet or add a route.
3. Confirm reachability: `ping <console-ip>`.
4. OSC is **UDP** to the console IP on port **10023** (MixMaster sends queries/sets and `/xremote` leases from an ephemeral local port; the console replies to the sender).
5. In MixMaster AI: **Settings → Console connection** → enter the console IP, leave port `10023`, leave *Connect to simulator* unchecked, press **Connect**. The link pill should show the IP with a green dot and the activity feed should report synced parameter counts.

Firewall notes: allow outbound UDP 10023 and inbound UDP from the console on the ephemeral port (stateful firewall typically handles this). WSL host interop requires the console to be able to reach the Windows host's UDP path; if the link reports no replies, confirm the UDP packets are not being NAT'd away.

## 2. Audio capture (X32 USB card)

The X32's USB card exposes the console's **Card Out** channels as a USB audio input device.

1. Connect the console's USB port to the PC and confirm the device appears:
   - **Settings → Audio capture → Refresh devices**. The entry should be flagged "looks like X32 USB".
   - Linux: `arecord -l` / `aplay -l` should list the X-USB card.
2. On the console route what you want measured to the card: **Routing → Card Out**. The X32 USB card (X-USB/X-USB2) exposes 32 card outputs; the default order is typically card 1..32 ↔ console channels/buses 1..32.
3. In MixMaster AI set:
   - **Console strips mapped from device channels 1..N** = number of card channels carrying console inputs (commonly 16 or 32).
   - If you route **Main LR** to two card channels, tick the checkbox and enter those **0-based device channel indices** (e.g. card out 31/32 on a 32-channel X-USB card → `30` and `31`).
4. Press **Start capture**. The top bar pill must read **Audio live**; Settings shows the device name, sample rate, block count and dropped-block counter. If the pill reads "Waiting for audio", the stream is open but no callbacks have arrived in the last 2 s — check routing/sample-rate conflicts with other audio software.

Expected mapping: console strip `n` → device channel `n-1`; virtual strips 33/34 = Main L/R when mapped. MixMaster does **not** synthesize audio: if the device is busy, missing, or has fewer channels than the map requires, capture fails with a visible error.

**Network-only level monitoring (no USB capture):** after connecting to the console, MixMaster subscribes to `/meters/1` over OSC every ~4 s. The returned blob carries per-channel input levels, from which the pipeline derives RMS/peak/clipping analysis (tagged `levelSource: "osc-meter"`) and runs the headroom and clipping rules even when no capture device is started (or when audio capture has been lost but meters are flowing). Spectral, feedback and room analysis still require captured PCM. The link is considered live only while OSC replies arrive within 6 s.

## 3. First run with hardware

1. Connect the console; wait for sync to complete.
2. Start capture on the X32-USB device (16 or 32 channels).
3. Open **Mixer**: faders/mute/name changes should move the console immediately; console-side changes should appear in MixMaster within ~1 s (state sync).
4. Play a test source on channel 1 and confirm the channel meter, spectrum, and AI analysis populate from real audio.
5. **Settings → Mode** starts in *Assisted mixing*. Verify **Run cycle** produces proposals when there is a real problem (e.g. deliberate clipping on a channel) and that *Apply* moves the console, journals the change, and that *Undo* restores it.
6. Test Live Performance: Main LR meters populated (if mapped), lead vocal level, alerts. Press **EMERGENCY AI STOP** and confirm the mode becomes Emergency protection; resume afterwards.
7. Verify **History** shows the journaled rows with verification status after the next cycle.

## 4. Room / PA measurement workflow

1. Measure the room (REW or similar): RT60 per octave band (63–4000 Hz) and/or a frequency response sweep, and note speaker/subwoofer positions and the measurement mic position.
2. **Room Tuning**: enter dimensions, capacity, surface absorption estimates (0..1), programme type, speaker positions/aim/coverage (x = across width, y = depth from stage front, z = height), subwoofers, mic position.
3. Paste RT60 values and/or frequency-response points into the import textareas; press **Parse RT60** / **Parse response**; press **Include parsed measurement in next run**.
4. Press **Save & run diagnosis**. Review the mode chart, RT60 vs target, issues tagged by domain. Save the venue under its name — each venue is its own row; never assume settings transfer between rooms.
5. Optional: verify the diagnosis against REW's own RT60/reverberation view. Room problems (modes, RT60) must be treated with acoustic treatment / speaker placement — not channel EQ; MixMaster will flag attempts to do otherwise.

## 5. Hardware validation checklist (to complete and record)

- [ ] Link sync completes; parameter counts recorded
- [ ] State sync round-trip (console change → UI within 1 s; UI fader → console)
- [ ] Mute and channel-name writes
- [ ] Multichannel capture at device sample rate; dropped-block count stable
- [ ] Main LR mapping meters match console meters
- [ ] Real measured health score matches visible mix condition
- [ ] Rule proposal → operator apply → console write → journal row → undo restores
- [ ] Autonomous mode: one controlled low-risk change verified on next cycle
- [ ] Deliberate feedback: detection frequency/confidence sane; rule action checked
- [ ] Emergency protection: mode switch and AI stop
- [ ] Connection recovery: pull cable/change console IP → reconnect attempt logged; restore → reconnects
- [ ] Venue save/load round-trip
- [ ] 30-minute stability run: no runaway faders, journal sane, UI responsive

Record results in PROJECT_STATUS.md and docs/TESTING.md. Until all items are checked on hardware, the app is simulator-validated only.
