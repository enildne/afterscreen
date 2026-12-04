# Afterscreen

[한국어](README.ko.md)

Use an iMac as a display for your Apple Silicon Mac, extended or mirrored, at the iMac's own resolution: up to 5120 × 2880 at 60 fps.

iMacs from late 2014 on have no Target Display Mode. Afterscreen gives them, and older iMacs too, a second life as a display. It is two menu bar apps, one on each Mac, connected by a cable or Wi-Fi. There is no capture card, no driver and no third-party library.

https://github.com/user-attachments/assets/3697271a-2277-4654-8ac2-8207e01cdc76

## Why Afterscreen

- **Sharp text at full resolution.** On a fast cable the screen goes out as GPU texture blocks, not as video, and the iMac's GPU draws them directly. There is no video decoder on the path, so there is no codec delay.
- **Any connection.** Thunderbolt, a USB-C cable, Ethernet or Wi-Fi. On slower links only the moving parts of the screen go out as video. Still parts stay at full resolution.
- **The fastest link, kept up to date.** Afterscreen picks the fastest link to the iMac. Plug in a cable mid-session and the stream moves to it between two frames, with no reconnect. If a link drops, the session continues over another one, and your windows stay where they are.
- **Old Macs welcome.** The receiver runs on macOS 10.15 Catalina or newer, Intel or Apple Silicon. Besides iMacs, a MacBook, a Mac mini or a Mac Pro with a monitor can also receive.
- **It feels like one display.** The Mac's sound plays on the iMac's speakers at the Mac's volume. The iMac's brightness follows the Mac's built-in display, matched in nits.

## Features

- **Display:** Extend or mirror. Four sizes, from Larger text to Most space. On a MacBook receiver, the stream fills the screen below the camera notch.
- **Picture:**
  - Gradient smoothing for 8-bit banding.
  - 10-bit output, and bicubic scaling when the stream is smaller than the panel.
  - Resolution and video bitrate follow the measured link.
- **Connection:**
  - Connects automatically to the last receiver, including after sleep.
  - On Ethernet and Wi-Fi, a receiver takes only Macs paired with it by a 6-digit code. Thunderbolt and USB cables connect without pairing.
- **Power:**
  - Connecting and disconnecting play a tile effect. Covering the screen, the stream opens over the iMac's desktop and closes back to it.
  - The sender can put the receiver to sleep or shut it down when you disconnect.
  - Closing a MacBook's lid on power keeps streaming.
- **Receiver settings from the sender:**
  - While connected, the sender's menu changes how and where the iMac shows the stream, its effect and what it shows with no sender. It also shows or hides the iMac's HUD.
  - Which connections the iMac accepts, its pairings and its permission to shut down are set on the iMac only.
- **Tools:**
  - A quality test that measures what your link sustains.
  - A live menu of link, throughput, latency, frame rates and resource use on both Macs.
- **Languages:** English and Korean. The iMac follows the language chosen on the sender, the system language by default.

<p align="center">
  <img src="assets/menu.png" width="380" alt="The sender's menu while streaming over Thunderbolt: link quality, throughput, latency, and 5120 × 2880 at 60 fps">
  <img src="assets/settings.png" width="380" alt="The sender's settings, with the iMac's own settings below">
</p>

## Performance

Measured with a 2017 27-inch 5K iMac (iMac18,3) receiving from an M5 Pro MacBook Pro:

| Link | Full-screen motion |
|---|---|
| Thunderbolt Bridge | 5K at 60 fps |
| USB-C cable (USB networking) | 5K at 60 fps |
| Gigabit Ethernet, direct cable | 5K at 60 fps, motion as 4K HEVC video |
| Wi-Fi | 15–60 fps, depending on the network |

## Requirements

**Sender:** an Apple Silicon Mac with macOS 14 Sonoma or newer. Sound on the iMac needs macOS 14.2. The app asks for Screen Recording, Local Network and, for sound, System Audio Recording.

**Receiver:** any Mac with macOS 10.15 Catalina or newer. All of them can use Wi-Fi. Cable links:

| Receiver | Cable links |
|---|---|
| iMac 2017–2020, iMac Pro | Thunderbolt 3, USB-C, Ethernet |
| iMac 2012–2015 | Thunderbolt 1 or 2 through Apple's Thunderbolt 3 to Thunderbolt 2 adapter, Ethernet |
| Apple Silicon iMac | Thunderbolt, USB-C, Ethernet where fitted |
| MacBook, Mac mini, Mac Pro | Thunderbolt or USB-C (Thunderbolt 1 and 2 through the adapter), Ethernet |

Tested on a 2017 27-inch 5K iMac over all four links. Other models meet the requirements but have not been tested yet.

## Getting started

1. From [Releases](https://github.com/lakystars/afterscreen/releases), download `Afterscreen-<version>.zip` (the sender) and `Afterscreen-Receiver-<version>.zip` (the receiver).
2. Unzip them. Move **Afterscreen** to Applications on the Apple Silicon Mac, and **Afterscreen Receiver** to Applications on the iMac.
3. Connect the Macs with a Thunderbolt, USB-C or Ethernet cable, or put them on the same Wi-Fi.
4. On the iMac, open **Afterscreen Receiver** and allow Local Network access when asked.
5. On the Apple Silicon Mac, open **Afterscreen** and allow Local Network access and Screen Recording.
6. Click the Afterscreen menu bar icon and choose **Connect** next to the iMac.

On the iMac, pressing Esc twice stops the session, and ⌥⌘I shows a heads-up display.

While connected, macOS treats the Mac's screen as shared and hides notification banners and their sounds. To keep them, allow notifications when mirroring or sharing the display in System Settings → Notifications.

### First launch

The release builds are not notarized by Apple, so macOS warns the first time you open them.

- **macOS 15 or newer:** open the app once, then click **Open Anyway** in System Settings → Privacy & Security.
- **macOS 14 or older:** Control-click the app, choose **Open**, then click **Open** again.

The builds are signed ad hoc, so Screen Recording and Local Network access do not carry over to a new version. macOS may ask again, or show the switch on while access is not applied. In that case, in System Settings → Privacy & Security, remove Afterscreen from the list, then add it again or allow it when macOS asks. Where the list has no remove button, turn Afterscreen off and on.

To build the apps yourself, see [Build](#build).

## Build

Requires Xcode on an Apple Silicon Mac.

```sh
zsh scripts/build_apps.sh
```

This builds `build/Afterscreen.app` (the sender) and `build/Afterscreen Receiver.app` (the receiver, universal).

The apps are signed with `AFTERSCREEN_SIGN_IDENTITY` when it is set, else with your Apple Development identity. Without either, they are signed ad hoc, and macOS asks for the permissions again after every build.

Tests:

```sh
swift test --package-path Core
swift test --package-path Sender
swift test --package-path Receiver
```

## Input sharing

The sender's keyboard and mouse can drive the receiver Mac, in place of a separate sharing app. The sender switches input by a hotkey and a click on the receiver's window (the default), and optionally also by an edge (right by default; the streamed display's own edge when nothing lies beyond it on that side, else the outer edge of the sender's physical screens; left, top or bottom can be chosen, and the receiver's opposite edge brings input back; for top and bottom, the receiver's same edge); the hotkey (Option+Z by default) works in either mode, and a click on the receiver's stream window brings input back. The receiver allows it in its settings and needs Accessibility permission; the sender needs Accessibility and Input Monitoring. Clipboard sharing is not part of it.

Wire format, for senders on other platforms. Messages `inputEvent` (0x2A, sender to receiver) and `inputControl` (0x2B, both ways) ride the cursor channel, and only go to a receiver whose welcome has `"inputInjection": true`. Little-endian; the payload is a `u8` kind, then:

| inputEvent | fields |
|---|---|
| 1 move | `f32 dx, f32 dy`: points of the sender's screen, +x right, +y down |
| 2 button | `u8 button, u8 down, u8 clickCount`: 0 left, 1 right, 2 middle, 3 back, 4 forward |
| 3 scroll | `i32 dx, i32 dy, u8 continuous`: +dy up, +dx left; 1 pixels, 0 wheel notches |
| 4 key | `u16 usage, u8 down, u8 modifiers, u8 autorepeat`: usage is USB HID Keyboard/Keypad page 0x07, never a modifier key (E0 to E7); 0 for a key without one |
| 5 modifiers | `u8 modifiers`: sent when only the modifiers changed |

| inputControl | fields |
|---|---|
| 1 enter | `f32 y, u8 reason, u8 modifiers`: sender to receiver, input is on the receiver; `y` 0...1 along the edge crossed (down a right or left edge, across a top or bottom one), NaN for none |
| 2 leave | `f32 y, u8 reason`: receiver to sender, input goes back |
| 3 release | sender to receiver: lift every key and button, input is back |
| 4 keepalive | sender to receiver, once a second while the receiver has input; 3 s of silence and the receiver gives input back. The receiver answers each one; 4 s without an answer and the sender takes input back |
| 5 mode | `u8 mode, u8 side`: mode 0 off, 1 edge, 2 click + hotkey, 3 hotkey only (no click return, no edge). A sender's "edge in full screen" option is its own business: it sends 1 with the chosen side while the receiver's stream is full screen; side is the sender's edge input leaves by, 0 right, 1 left, 2 top, 3 bottom (it may be left out: 0), then an optional `u8 flags` (left out: 0): bit 0 the receiver shows a short notice as input arrives, bit 1 the receiver brings its stream to the front whenever input leaves it, bit 2 (4) the receiver sends a 6 position (below) when input comes back by the sender's hotkey or by a click on the receiver. Input arrives at the receiver's opposite edge (right and left) or the same edge (top and bottom), and leaves there to come back; for top and bottom, only once the pointer has left that edge, so the push that brought input does not take it back |
| 6 position | `f32 x, f32 y`, receiver to sender, only when flags bit 2 was set and the receiver's stream shows: where the receiver's pointer was, 0 to 1 across and down the stream's picture on the receiver (a window or the full screen), sent after a release (the sender's hotkey) or after a leave by click. The sender may put its pointer at the same share of the streamed display; it takes it for a second or two after the return, once. Also sender to receiver, right after an enter by the hotkey, when the sender's pointer is on the streamed display: where it was, as a share of that display; the receiver puts its pointer at the same share of the picture, once |

**Input only.** A sender may stop the picture and keep the session: it sends `streamStop` (0x2C, empty payload, main connection) only to a receiver whose welcome has `"streamPause": true`, after its last frame. The receiver closes its stream window, forgets the stream config and drops any frame that still arrives; the connection, the pairing, the cursor channel and its input keys stay, and so do the sender's pings (a silent link still ends the session, with no resume, since there is no picture to resume). A receiver may ask for either with `streamRequest` (0x2D, receiver to sender, main connection, payload `u8`: 0 input only, 1 show the picture); the sender may ignore it. To show the picture again the sender runs the usual probe, then a new `config`, as at the start. A session always starts with the picture; input only is reached from a live stream. While it lasts the receiver gives no 6 position and shows no notice, and a sender should not treat a full-screen state reported earlier as current; the Mac sender treats input only as full screen, so its right or left edge option applies.

Modifier bits: 1 Shift, 2 Control, 4 Alt (Option), 8 Meta (Command, Windows, Super), 16 Caps Lock. Reasons: 0 edge, 1 hotkey, 2 click, 3 menu, 4 timeout. `Core/Tests/AfterscreenCoreTests/InputWireTests.swift` holds byte vectors; `Core/Sources/AfterscreenCore/Input/InputRouter.swift` and its tests state the switching rules (edge and hotkey detection, held keys lifted at a switch, return when the link drops) with no platform code. A platform writes only an event capture that can swallow events (`InputCapturing`), a key code map to HID usages, and a pointer warp.

Details a sender must follow, so every platform feels the same on the receiver:

- **move**: relative, in the sender's logical points: device pixels divided by the display's scale factor (Windows: 100 % scaling is one point per pixel; macOS points as they are). It is the distance the sender's own pointer moved, pointer acceleration already applied, so it feels as it does locally; the receiver adds it as it is, with no acceleration or scaling of its own. Send each move as it comes, or sum several; there is no rate to keep. The values must be finite.
- **button**: 0 left, 1 right, 2 middle, 3 back (X1), 4 forward (X2). `clickCount` is the number of clicks in a row, counted by the sender when its system does not (the system's double-click time and distance; 1 for a lone click); the down and its up carry the same count.
- **scroll**: signs are as the sender's system delivers them after its own direction setting (natural scrolling included), with `+dy` toward the top of the document and `+dx` toward the left, as Windows' positive wheel delta. `continuous` 1: pixels, in logical points, for touchpads and high-resolution wheels. `continuous` 0: whole notches (lines); a high-resolution wheel adds its partial notches up (Windows: 120 units to a notch) and sends whole ones, or sends pixels. A receiver may flip directions for its own scroll reverser.
- **key**: `usage` is the key's position, not its character: USB HID Keyboard/Keypad page 0x07, from the scan code (Windows) or the evdev code (Linux), whatever the layout in use. `modifiers` is the modifier state at the time of the event. `autorepeat` is 1 for a repeat of a key still down; a sender does not send repeats of a key it saw go down before input switched here. Modifier keys themselves (usages E0 to E7) are never sent as keys, only as `modifiers` events; left and right are not told apart. A key with no usage is not sent (and is swallowed while the receiver has input).
- **modifiers**: the whole state, sent when it changes with no key. Caps Lock is a state bit (16), not a key press.
- **enter**: `modifiers` names modifiers the receiver should treat as already down. Senders send 0: modifiers held when input switched stay hidden from the receiver until released. Receivers ignore it.
- **leave** `y` and **enter** `y`: 0 to 1 along the edge, from the top or the left, over the whole length of the sender's edge; NaN when input did not cross an edge.
- **hotkey**: a sender-side rule, not on the wire. A chord of Control, Option or Command with a key (not Shift alone), default Option+Z, taken by the sender and never sent on.

Key map: Windows and Linux sender map their codes to HID usages directly (the codes are near one to one). `MacKeyMap` (`Core/Sources/AfterscreenCore/Input/InputModifiers.swift`) is the Mac side of the table, and `Core/Tests/AfterscreenCoreTests/InputWireTests.swift` tests it. Beyond letters, digits, punctuation, F1 to F20, navigation, the keypad and the arrows it has the Application key (0x65), keypad comma (0x85), International 1 and 3 (Ro 0x87, Yen 0x89), and LANG1 and LANG2 (0x90 Kana, 0x91 Eisu; Korean keyboards' Hangul 0x90 and Hanja 0x91). A receiver plays PrintScreen (0x46), ScrollLock (0x47) and Pause (0x48) as F13, F14 and F15, and Non-US # (0x32) as the backslash, since a Mac has no such keys. Usages it cannot play (Henkan 0x8A, Muhenkan 0x8B and the like) are skipped.

### Input authentication

Input moves keys on the receiver, so every input message is signed; a stranger on the same network cannot send any. Only HMAC-SHA256 and HKDF-SHA256 are needed. `Core/Sources/AfterscreenCore/Protocol/InputAuth.swift` holds the same rules in its comment, and `Core/Tests/AfterscreenCoreTests/InputAuthTests.swift` holds byte vectors computed apart from the Swift code.

1. Secret `S` (32 bytes), never sent, the one a handover proves; `token` is the 16 bytes of the welcome's `handoverToken`:
   - with the receiver's pairing key: `S = HMAC-SHA256(key: pairing key, "afterscreen handover" ‖ token)`
   - without one (a cable that needs no pairing): `S = SHA-256("afterscreen handover" ‖ token)`
2. The sender opens the cursor channel with a `cursorChannel` message: `u32 channelToken` (from the welcome), `u8[16] senderNonce` (fresh random per channel), `u8[32] proof`, with `proof = HMAC-SHA256(key: S, "afterscreen cursor-channel" ‖ u32 channelToken ‖ senderNonce)`. The nonce and proof may be left out together (a sender that plays no input): the channel then carries cursor and sound only, and input on it is dropped. A proof that fails, or a nonce the receiver has seen in this session, is refused. A channel with a proof replaces one without.
3. Channel key `K = HKDF-SHA256(ikm: S, salt: senderNonce, info: "afterscreen input v1", 32 bytes)`.
4. Every `inputEvent` and `inputControl` payload on that channel ends with `u32 seq, u8[16] tag`, where `tag` is the first 16 bytes of `HMAC-SHA256(key: K, u8 direction ‖ u8 messageType ‖ u32 seq ‖ payload)`. `payload` is the bytes before `seq`; `direction` is 0 for sender to receiver and 1 for receiver to sender; `messageType` is 0x2A or 0x2B.
5. Each direction counts on its own, from 1; a message is accepted only when its tag is right and its `seq` is higher than the last one accepted (gaps are fine). A message that fails is dropped. A sender whose counter would pass 2^32 - 1 opens a new channel.
6. After a handover or a resume the sender opens a new channel: a new nonce, so a new `K`, and both counters start from 1 again. Nothing signed for one channel verifies on another.

Input is sent over the pairing key only when the receiver was paired; over a cable with no key it is signed with the token's secret, which never leaves the cable. This signs, it does not encrypt: key contents are readable on the wire.

## Limitations

- The iMac's keyboard and mouse are not passed to the Mac.
- Wi-Fi quality depends on the network. Latency spikes show as brief pauses, and a cable avoids them.
- Full-screen video in Chrome on a virtual display runs at about 45–60 fps. Safari holds 60 fps.

## License

MIT. See [LICENSE](LICENSE).

iMac, Mac and macOS are trademarks of Apple Inc. Thunderbolt is a trademark of Intel Corporation. Afterscreen is not affiliated with or endorsed by Apple.

The demo video shows Big Buck Bunny © 2008 Blender Foundation, [CC BY 3.0](https://creativecommons.org/licenses/by/3.0/).
