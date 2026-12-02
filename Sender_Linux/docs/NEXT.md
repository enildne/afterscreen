# What to do next, and what we learned

Written at the end of the first long session. Order is the order we would do it in.

## 1. Next work

### A. Wi-Fi and pairing (verified 2026-12-02 on the real receiver; see the end of this section)
Verified: with the receiver's "paired Macs only" on, a Wi-Fi connect asked for the code, the 6 digits from the iMac paired it (key stored), and a second connect used the key without a code. Wi-Fi streaming at 0.11-0.15 Gbps measured: 60 fps sent and about 58 shown at 20-22 Mbit/s once settled. Seen: a first-second burst (122 Mbit/s, RTT 45 ms) followed by a few seconds of no frames; unexplained (static screen or gating), worth a look. Open: a wrong code, and the web page's code box on a real receiver (the CLI path and the stdin hand-off are tested separately). The web page picks the path with `run --addr`.

- Run `stream` against the receiver's Wi-Fi address and enter the 6-digit code. The Auth / Pair / PairWrong
  code in `afterscreen-sender/src/session.rs` has only been checked against the protocol vectors.
- Check that the receiver accepts Wi-Fi (receiver settings) and that the stream path and bitrate adapt:
  the QP controller (`stream.rs`, 16..34) follows 40% of the measured link; Wi-Fi will exercise it.
- Hybrid is the only sensible path on Wi-Fi; verify the video layer survives a slow link (QP goes up, drops stay low).
- Handle `Reconfigure` and link changes (Windows has `RoutePlanner`, `FasterLinkPolicy`).

### B. One command to connect (done: `afterscreen run`)
- Done: discovery, address choice by local subnet (no probing connection: the receiver treats even a bare connect
  as a session start and then answers "busy"), reconnect on link loss, no reconnect after the receiver ended it.
- Verified on the real receiver (2026-12-02): after a cable pull and replug it reconnected by itself (same address and
  port); after the receiver's "disconnect" it stopped with exit status 0 and did not reconnect.
- Not yet verified: reconnecting after the Receiver app was restarted (the port changes, so the rediscovery path runs).
- Missing: choosing between several receivers interactively, a systemd user service to start it at login.
- Persistent NetworkManager setup is the user's decision (the wired profile is `ipv4.method link-local` now;
  revert with `nmcli connection modify "Wired connection 1" ipv4.method auto`).

### C. Frame time and drops (investigated 2026-12-02: no change needed)
- Measured with a moving test window (`ffplay -f lavfi testsrc2`, 60 fps) on the mirrored panel: capture 71-72 fps,
  sent 62-63 fps, receiver shows 60 fps. The "dropped" frames (about 530/min with the old definition) were the
  compositor making more frames than the 60 fps stream: Mutter ignores the requested maximum frame rate
  (DMA-BUF or shared memory, panel refresh 165 Hz). Not a loss.
- A pass of the loop takes 10 ms on average (diff 1.5-2.2, tiles 0.4-1.0, video 6.3), worst 17-22 ms, about 7 passes
  per second longer than a frame interval. The statistic now counts only frames lost while the loop ran late
  (gap above 1.5 frame intervals): about 80/min in that test.
- Not done because not needed: holding PipeWire buffers instead of copying (would save about 12 wasted 2.8 ms GPU
  copies a second), pipelining the video encode (8-13 ms synchronous). Revisit if a heavier scene shows real drops
  or if sent fps falls below 60. The loop prints `pass avg/worst (diff tiles video) slow` every second to check this.
- Video is encoded from the live DMA-BUF, which can be a frame newer than the tile snapshot. Harmless so far.

### D. Remaining sender features (Windows/Mac have them)
Done 2026-12-02: brightness follow (opt-in `--brightness on`; the receiver then changes its own screen brightness,
so it is off by default), `congestionNotice` (Mac rule, with the quantiser rise standing in for the bitrate drop).
- `language`: sent as `korean` by default (decided with the person; `--language english|off` to change). The receiver
  only understands `"english"` / `"korean"` / `"system"` (`Language` in `L10n.swift`); the Windows sender's `"ko"` is
  silently ignored there. The receiver then switches its own UI language to follow the sender's.
Still open:
- (done) Real GPU utilisation: busiest engine from the per-process i915 `drm-engine-*` counters in `/proc/self/fdinfo` (no privileges; other drivers fall back to the time spent in video work).
- BC1 on the GPU (only used in tile-only mode), LZ4 on the GPU (only used when the link is congested).
- HEVC Main (8 bit) fallback: done for receivers that decode HEVC but not Main10 (`AFTERSCREEN_MAIN8=1` forces it; replay shows no rule violations, iMac decodes it). Still open: H.264 for receivers without HEVC (different headers and encoder; they get tiles only today).
- `Reconfigure` belongs to handover: the Mac sender sends it only when it moves a running session to another
  connection (`finishSwitch`), and the receiver accepts it only for the same picture size. So it comes with the
  `Handover*` messages and a second link (cable <-> Wi-Fi), after the Wi-Fi work; there is nothing to trigger or test
  with one cable. Windows has `RoutePlanner` and `FasterLinkPolicy` for the decisions. `KeyRequest` is handled.
- Tray icon: done (front end of the web server). Not done: autostart of the tray at login (needs a .desktop entry or service; the user said not to install anything yet). The systemd user service for auto start is done (`scripts/install-service.sh`, not enabled here).
- Sound: done 2026-12-02 (verified on the iMac with a tone, YouTube and a music video; mute/restore, live toggle and crash recovery checked). Not done: the `Volume` message (the receiver keeps its own volume instead of following this PC's), headphone detection (Mac stops the tap when headphones are plugged), output device changes while streaming (capture follows the default sink only at start), audio statistics from the receiver (`audioBufferMs`, `audioUnderruns` arrive in ReceiverStats, not shown yet).

### E. Tools worth adding
- Record and replay: done (`stream --record`, `replay`). It composites like the receiver and checks that a video
  picture exists before tiles are masked with it, that VideoParams precede VideoFrame, that the first video frame is
  a keyframe, and that every TileFrame parses and fits. A frame of the test window matched ffmpeg's own frame.
  Missing: a numeric error against the source (the source is not recorded; Windows `ReplayCheck` has the tone
  curve between tile and video areas, worth porting).
- A `--fps` above 60 is untried.

## 2. Facts that cost time to find

Protocol
- `CursorPos` is normalised 0..1 (top-left origin), not pixels. `CursorImage` size and hotspot are stream pixels.
- The first message on the cursor connection must be `CursorChannel`; keep it in the same send queue as the cursor
  messages that follow, or the receiver answers "busy" and no cursor shape arrives.
- The HUD shows the video layer only when SenderStats carries `videoBitrate`; without it the receiver assumes the
  encoder failed and prints "BC1 on N tiles". Drops are frames overwritten before the loop took them.
- A video frame must be sent before the tile frame that masks tiles with it; an empty tile frame presents it.
  In hybrid mode a frame is two pictures, so the send-queue limits are doubled.
- VideoParams carries VPS, SPS, PPS without start codes; VideoFrame is 4-byte big-endian length + slice NALs only.

Capture
- Mutter's before-paint path records a directly scanned-out (fullscreen) window only into **DMA-BUF** buffers, so a
  shared-memory stream gets no frames in fullscreen on the physical panel. Ask for LINEAR DMA-BUF (the stream is then
  fine). The virtual monitor never had the problem.
- PipeWire cursor metadata is only delivered if the meta request uses a size *range* and is sent with
  `update_params` after the format is fixed (a fixed size or connect-time param is ignored).
- Mutter rewrites its buffers within tens of ms; anything that reads the DMA-BUF later sees a newer frame.
- Frames only arrive when something changed; a static screen is not a stall.

Video
- The Intel low-power encoder rejects P slices: code the inter picture as a B slice with both reference lists equal
  (GPB). It does not support strong intra smoothing; AMP and CU QP delta are required.
- CBR moved the QP per 64x64 CTU: tile-sized colour boxes and crushed light greys. Constant QP per picture does not.
  Measured: 19% of pixels off by more than 8 with CBR, 3% with CQP; the 4:2:0 floor is about 2%.
- VPP BGRx -> P010 with BT.709 limited range stated explicitly gives white 939/940 (receiver reads every video
  stream as BT.709 video range, no VUI needed). Reading the VA reconstruction surface back is garbage; decode with ffmpeg.
- Coded height is a multiple of 8; 2880x1620 is coded 1624 with a conformance window, which ffmpeg and the iMac decode correctly.

CPU
- rayon workers spin after short jobs: 32 threads cost 79% CPU for 1.3 ms of change detection, 3 threads 27%.
  Change detection has its own 3-thread pool.
- On this iGPU the cached host-visible memory type is as fast as GPU-only memory; a compute shader whose
  invocations read neighbouring pixels of one row is 5x faster than one row per invocation.

Operating the stream
- Never `pkill -f` a stream (it also kills the shell). SIGTERM the pid, wait 5 s; a leftover or killed stream makes
  the next connect fail with "busy" / "reconnected". Check `pgrep -x afterscreen` before starting one.
- Two streams writing one log file interleave; use one log per run.
- `afterscreen_*` GPU/VA correctness tests compare against independent references (CPU loops, ffmpeg); keep that habit.

## 3. Environment (this PC)
Ubuntu 26.04, GNOME Shell 50.1, kernel 7.0, Intel iGPU (RPL-S) renders and encodes; the NVIDIA GPU is not used.
Installed for this work: `vainfo`, `intel-media-va-driver-non-free`, `libva-dev`, `libpipewire-0.3-dev`, `libspa-0.2-dev`,
`libdrm-dev`, `libavahi-client-dev`, `avahi-utils`, `libclang-dev`, `ffmpeg`. The Windows sender sources are in this repository (`Sender_Windows/`, the branch is based on the Windows fork);
the separate reference clone is gone.
