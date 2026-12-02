# Afterscreen Sender for Linux

Sends a GNOME (Wayland) desktop, or an extra virtual monitor, to the Afterscreen Receiver on a Mac.
Protocol version 11, the same as the Mac and Windows senders. Written in Rust.

Status: working on Ubuntu 26.04 / GNOME 50 with an Intel iGPU, to a 2017 iMac over a 1 Gbit cable.
Everything below was run on that setup; nothing else is verified. See `docs/NEXT.md` for what is left.

## What works

| Area | State |
|---|---|
| Discovery (`_afterscreen._tcp`, mDNS, no Avahi needed) | works |
| Handshake, link probe | works over a cable (the receiver skips pairing on a cable) |
| Pairing code flow (Auth / Pair) | written, **never run on a real receiver** (needs Wi-Fi) |
| Capture | Mutter ScreenCast over D-Bus (no portal dialog) + PipeWire, DMA-BUF |
| Screens | mirror a monitor (`eDP-1`) or add a virtual monitor (`virtual:2880x1620`) |
| Cursor | PipeWire cursor metadata, own TCP channel, shape as PNG |
| Tile path | BC7 / BC1, LZ4, Mac motion/settle policy |
| Video layer (hybrid) | HEVC Main10 on the Intel GPU (VA-API), constant QP 16..34 adjusted to the link |
| GPU tile path | snapshots, change detection and BC7 encoding in Vulkan compute (bit-identical to the CPU encoder) |
| HUD statistics | sender stats follow the Mac definitions (drops, blocks, compression, CPU, memory, GPU time, Deband) |
| Brightness follow | `--brightness on` (opt-in: it changes the receiver's own brightness); reads `/sys/class/backlight` |
| Receiver language | sends `korean` by default so the receiver's UI follows it (`--language english|off` to change); the receiver reads only `english` / `korean` |
| Quality notice | sent when the video quantiser had to rise a lot for 5 s (Mac rule), at most every 10 min |
| Sound, tray UI | not done |

Measured (full-screen video, 2880x1620 at 60 fps, wired): CPU 141% at the start of the CPU work, 6% now.
Sent and shown at 55-60 fps.

## Build and run

Needs: Rust, `libpipewire-0.3-dev`, `libspa-0.2-dev`, `libva-dev`, `libclang-dev`, `intel-media-va-driver-non-free`,
the Vulkan loader and the Intel Vulkan driver (`mesa-vulkan-drivers`), and `ffmpeg` only for the quality tools.

```
cargo build --release
./target/release/afterscreen run --connector virtual:2880x1620
```

`run` finds the receiver by itself (mDNS; the port is not fixed), picks an address on a subnet we are in
(link-local cable first, then other IPv4), and streams. By hand: `discover` prints address, port and id, then
`stream <ip> <port> --peer <id> ...`.
The wired link needs an IPv4 link-local address on the NIC (NetworkManager: `ipv4.method link-local`).

Start at login: `scripts/install-service.sh --enable` installs the binary to `~/.local/bin` and a systemd user
service (`contrib/afterscreen-sender.service`) that runs `afterscreen run --connector virtual:2880x1620`;
`--remove` undoes it. The script changes nothing outside your home directory and starts nothing without `--enable`.
The service ends (and stays stopped) when the receiver itself ended the session. Pair by hand first where a code
is needed: a service has no keyboard.

Stop a running stream with SIGTERM to its pid (it sends a Bye and the receiver cleans up). Never `pkill -f` it,
and wait about 5 seconds before starting the next one, or the receiver answers "reconnected" / "busy".

### Commands

| Command | Use |
|---|---|
| `run [--name R] [--connector X] ...` | **one command**: find a receiver, pick the address, connect, stream, reconnect when the link drops (not after the receiver itself ended the session) |
| `discover [s]` | find receivers |
| `pair`, `probe`, `stream <ip> <port> [--peer id] [--connector X] [--fps N] [--path auto/tile/hybrid] [--gpu on/off] [--seconds N]` | connect, measure the link, stream |
| `pairs` | list stored pairings (`~/.config/afterscreen-sender/`, mode 0600) |
| `capture`, `cursor-test`, `bench-tiles`, `bench-live`, `bench-hybrid <connector> <s>` | capture and speed tests, no network |
| `vaapi-info`, `gpu-test`, `gpu-diff-test`, `gpu-bench` | GPU capability and correctness tests |
| `vq-encode`, `vq-compare` | video quality against the source (needs ffmpeg), see below |
| `stream ... --record f.wire`, `replay f.wire [--png-every N]` | record what was sent, then composite it like the receiver (BC7/BC1, LZ4, video mask, HEVC via ffmpeg), check the protocol rules, write PNGs to `out/replay/` |

Environment switches: `AFTERSCREEN_NO_GPU=1` (CPU tile path), `AFTERSCREEN_NO_ZEROCOPY=1` (upload video through the CPU),
`AFTERSCREEN_NO_DMABUF=1` (shared-memory capture), `AFTERSCREEN_PROBE_THREADS=N`, `AFTERSCREEN_DEBUG_FRAMES=1`,
`AFTERSCREEN_DEBUG_CURSOR=1`.

## Layout

```
crates/
  afterscreen-protocol   framing, messages, pairing, handover, tile frame, wire payloads (no OS APIs)
  afterscreen-transport  TCP connection, priority queue, TCP_INFO
  afterscreen-discovery  mDNS browse
  afterscreen-tiles      BC7/BC1 encoders, change detection, Mac tile policy (no OS APIs)
  afterscreen-capture    Mutter ScreenCast + PipeWire, cursor, DMA-BUF, snapshot hook
  afterscreen-vaapi      libva bindings, HEVC Main10 headers and encoder (VPP + VDEnc)
  afterscreen-gpu        Vulkan (ash) + WGSL (naga): DMA-BUF import, snapshot ring, diff, BC7
  afterscreen-sender     session flow, pairing store, stream loop, statistics
  afterscreen-cli        the `afterscreen` binary
scripts/                 probe.sh, gen_testvectors.py (independent reference), tone_compare.py
testvectors/             protocol known-answer vectors
docs/NEXT.md             what to do next, and the facts that cost time to find
```

## How a frame travels

1. Mutter renders into a DMA-BUF; the PipeWire callback snapshots it on the GPU (Mutter reuses the buffer within
   tens of ms) and posts a token to a one-slot mailbox (a slow loop drops frames, it never queues them).
2. The loop takes the newest snapshot, the GPU diff says which 64x64 tiles changed, the Mac policy marks each
   tile: still change -> BC7, in motion -> video run (no data), lossy and still for 0.1 s -> BC7 again.
3. Tiles in motion: the live DMA-BUF is imported into VA-API, converted to P010 (BT.709, limited range, stated
   explicitly) and encoded; the VideoFrame goes out before the TileFrame that masks tiles with it.
4. BC7 runs are encoded by the compute shader, then stored or LZ4-packed and sent.

## Tests

`cargo test` (53 tests). The GPU tests skip themselves where there is no Intel Vulkan device.
Protocol vectors come from `scripts/gen_testvectors.py`, written from the spec, not from the Rust code.
Picture quality is checked with `vq-encode` + ffmpeg + `vq-compare` (BT.709 limited range decoding like the receiver).

## Recordings contain your screen

`--record` and the PNGs `replay` writes hold whatever was on the screen at the time (terminals, mail, chats).
They go to `out/`, which is git-ignored; do not share or commit them.

## Rules we follow

- Read the receiver (`Receiver/Sources`), the Mac sender and the Windows sender before guessing a protocol detail.
- The user judges the picture on the receiver; statistics only say what was sent.
- No secrets, serials, MACs or hostnames in code, docs or commits. `probe-results/` and `out/` are git-ignored.
