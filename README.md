> **감사의 말.** 이 프로젝트는 [lakystars/afterscreen](https://github.com/lakystars/afterscreen)을 바탕으로 합니다. iMac을 디스플레이로 되살리는 아이디어와 Receiver, Mac 송신기, 프로토콜을 만들고 MIT 라이선스로 공개해 주신 lakystars 님께 깊이 감사드립니다. 이 포크는 그 위에 얹은 것이고, 원본의 저작권 고지와 라이선스는 [LICENSE](LICENSE)에 그대로 있습니다.
> 
> <details><summary>English</summary>
> 
> **Thanks.** This project builds on [lakystars/afterscreen](https://github.com/lakystars/afterscreen). Heartfelt thanks to lakystars for the idea of giving iMacs a second life as displays, for the receiver, the Mac sender and the protocol, and for releasing it under the MIT license. This fork sits on top of that work; the original copyright notice and license are kept in [LICENSE](LICENSE).
> 
> </details>

# Afterscreen (enildne fork)

iMac을 Apple Silicon Mac의 디스플레이로 쓰는 [Afterscreen](docs/original-readme.md)에, **Windows·Linux 송신기**와 **키보드·마우스 공유**를 더한 포크입니다. 이 문서는 포크에서 추가한 것을 중심으로 씁니다. 원본의 설명은 [요약](#원본-afterscreen-요약)으로 줄였고, 전문은 [docs/original-readme.md](docs/original-readme.md)와 [README.ko.md](README.ko.md)에 있습니다.

<details>
<summary>English</summary>

This fork adds **Windows and Linux senders** and **keyboard and mouse sharing** to [Afterscreen](docs/original-readme.md), which turns an iMac into a display for an Apple Silicon Mac. This page covers what the fork adds. The original is summarised [below](#원본-afterscreen-요약) and kept in full in [docs/original-readme.md](docs/original-readme.md).

</details>

## 이 포크가 추가한 것

| 영역 | 내용 | 문서 |
|---|---|---|
| **Windows Sender** | Windows PC 화면(또는 가상 확장 모니터)을 Receiver로 보냅니다. C# / .NET 8, D3D11, Media Foundation. Intel QSV와 NVIDIA 인코더. 소리, 유선·Wi-Fi 경로 선택, 트레이 앱 | [Sender_Windows/README.md](Sender_Windows/README.md) |
| **Linux Sender** | GNOME(Wayland) 화면 또는 가상 모니터를 보냅니다. Rust. PipeWire, VA-API HEVC, Vulkan BC7 타일. 브라우저 UI와 트레이 | [Sender_Linux/README.md](Sender_Linux/README.md) |
| **키보드·마우스 공유** | 송신기의 키보드와 마우스로 Receiver Mac을 조작합니다. 단축키, 가장자리, 클릭으로 넘기고 돌아옵니다. Mac, Windows, Linux 송신기가 지원합니다(Linux는 가장자리 모드 없음) | [아래](#키보드마우스-공유), [프로토콜](docs/input-sharing-protocol.md) |
| **입력만 공유** | 화면 스트림을 끄고 연결과 입력만 유지합니다 | [아래](#키보드마우스-공유) |
| **여러 Sender 동시 수신** | Receiver 한 대가 Sender 여러 대를 창으로 나란히 받습니다. Sender마다 입력 공유를 따로 씁니다 | [아래](#여러-sender와-입력-허브), [기록](docs/multi-sender-receiver-plan.md) |
| **입력 허브** | 한 Sender의 키보드·마우스를 Receiver를 거쳐 다른 Sender로 넘깁니다(Mac, Windows, Linux Sender가 받을 수 있음) | [아래](#여러-sender와-입력-허브), [기록](docs/multi-sender-input-hub.md) |
| **Receiver 창** | 창 모양과 위치, 크기를 기억합니다 | |
| **Intel QSV 튜닝** | 유선에서 필요한 만큼만 쓰는 품질 기반 비트레이트(Quality 100). 인코더 용량 측정 오류 수정 | [Sender_Windows/README.md](Sender_Windows/README.md) |

세 송신기(Mac, Windows, Linux)는 같은 프로토콜(protocol 11)로 같은 Receiver에 연결합니다. Receiver는 송신기 종류를 가리지 않습니다.

### 송신기별 기능

✅ 지원 · △ 일부 · — 없음

| 분류 | 기능 | Mac | Windows | Linux (GNOME) |
|---|---|---|---|---|
| 화면 | 미러링 | ✅ | ✅ | ✅ |
| | 확장 모니터 | ✅ | ✅ 가상 모니터 드라이버 필요 | ✅ |
| 연결 | 페어링 코드 | ✅ | ✅ | ✅ |
| | 끊김 없는 케이블↔Wi-Fi 전환 | ✅ | ✅ | — |
| 소리·밝기 | 소리 재생 | ✅ | ✅ 기본 꺼짐 | ✅ 기본 꺼짐 |
| | Receiver 음량이 Sender를 따라감 | ✅ | ✅ | — |
| | 밝기 따라가기 | ✅ | ✅ | ✅ 기본 꺼짐 |
| Receiver 제어 | 송신기에서 표시 설정 바꾸기 | ✅ | ✅ | — |
| | 연결을 끊을 때 잠자기·종료 | ✅ | ✅ | — |
| | 화면 언어를 Sender에 맞춤 | ✅ | ✅ | △ 직접 선택, 기본 한국어 |
| 입력 | 단축키·클릭으로 넘기기 | ✅ | ✅ | ✅ |
| | 화면 가장자리로 넘기기 | ✅ | ✅ | — Wayland 제약 |
| | Receiver를 두 모니터 사이에 두기 | ✅ | — | — |
| | 화면 없이 입력만 공유 | ✅ | ✅ | △ 명령줄만 |
| | Receiver 자체 키보드·마우스 받기 | ✅ | — | — |
| | 다른 Sender의 입력 받기 (입력 허브) | ✅ | ✅ | ✅ |
| 클립보드 | 텍스트·이미지 공유 | △ Universal Clipboard 이용 (같은 Apple ID) | ✅ | — |
| 앱 | 로그인 시 자동 시작 | ✅ | ✅ | △ systemd 서비스 |
| | 조작 화면 | 메뉴 막대 | 트레이·창 | 웹·트레이·명령줄 |

<details>
<summary>English</summary>

| Area | What it adds | Docs |
|---|---|---|
| **Windows Sender** | Sends a Windows PC's screen, or a virtual extended monitor, to the receiver. C# / .NET 8, D3D11, Media Foundation, Intel QSV and NVIDIA encoders, sound, wired and Wi-Fi link choice, a tray app | [Sender_Windows/README.md](Sender_Windows/README.md) |
| **Linux Sender** | Sends a GNOME (Wayland) screen or a virtual monitor. Rust, PipeWire, VA-API HEVC, Vulkan BC7 tiles, a browser UI and tray | [Sender_Linux/README.md](Sender_Linux/README.md) |
| **Keyboard and mouse sharing** | The sender's keyboard and mouse drive the receiver Mac; input moves by hotkey, edge or click. Supported by the Mac, Windows and Linux senders (Linux has no edge mode) | [below](#키보드마우스-공유), [protocol](docs/input-sharing-protocol.md) |
| **Input only** | Stops the picture and keeps the connection and input | [below](#키보드마우스-공유) |
| **Several senders at once** | One receiver shows several senders side by side in windows; each sender has its own input sharing | [below](#여러-sender와-입력-허브), [notes](docs/multi-sender-receiver-plan.md) |
| **Input hub** | One sender's keyboard and mouse reach another sender through the receiver (Mac, Windows and Linux senders can receive) | [below](#여러-sender와-입력-허브), [notes](docs/multi-sender-input-hub.md) |
| **Receiver window** | Remembers the window's presentation, position and size | |
| **Intel QSV tuning** | Quality-based rate control on wired links (quality 100), so only what is needed is sent; a fix to the encoder capacity benchmark | [Sender_Windows/README.md](Sender_Windows/README.md) |

All three senders (Mac, Windows, Linux) speak the same protocol (protocol 11) to the same receiver, which does not care which one it talks to.

### Features by sender

✅ supported · △ partly · — not available

| Group | Feature | Mac | Windows | Linux (GNOME) |
|---|---|---|---|---|
| Display | Mirror | ✅ | ✅ | ✅ |
| | Extended monitor | ✅ | ✅ needs a virtual display driver | ✅ |
| Connection | Pairing code | ✅ | ✅ | ✅ |
| | Cable↔Wi-Fi handover without a break | ✅ | ✅ | — |
| Sound and brightness | Sound | ✅ | ✅ off by default | ✅ off by default |
| | Receiver volume follows the sender | ✅ | ✅ | — |
| | Brightness follow | ✅ | ✅ | ✅ off by default |
| Receiver control | Change display settings from the sender | ✅ | ✅ | — |
| | Sleep or shut down on disconnect | ✅ | ✅ | — |
| | Receiver UI follows the sender's language | ✅ | ✅ | △ chosen by hand, Korean by default |
| Input | Switch by hotkey or click | ✅ | ✅ | ✅ |
| | Switch at the screen edge | ✅ | ✅ | — Wayland |
| | Receiver between two displays | ✅ | — | — |
| | Input only, no picture | ✅ | ✅ | △ command line only |
| | Accept the receiver's own keyboard and mouse | ✅ | — | — |
| | Accept another sender's input (hub) | ✅ | ✅ | ✅ |
| Clipboard | Text and images | △ through Universal Clipboard (same Apple ID) | ✅ | — |
| App | Start at login | ✅ | ✅ | △ systemd service |
| | Controls | menu bar | tray and window | web, tray, command line |

</details>

## 키보드·마우스 공유

송신기의 키보드와 마우스가 Receiver Mac을 조작합니다. 별도의 공유 앱이 필요 없습니다.

- **넘기는 방법**: 단축키(기본 Mac `Option+Z`, Windows `Alt+Z`), Receiver 창 가장자리, 화면 클릭. 모드는 끔 / 단축키만 / 단축키+클릭(기본) / 가장자리 중에서 고릅니다.
- **돌아오는 방법**: 같은 단축키, Receiver 창 클릭, 반대쪽 가장자리. 연결이 끊기면 자동으로 돌아옵니다.
- **포인터 위치 이어받기**: 단축키나 클릭으로 넘길 때 포인터가 같은 비율의 위치에서 이어집니다.
- **입력만 공유**: 화면 스트림을 끄고 입력만 씁니다. 스트림은 켜고 끌 수 있습니다.
- **Receiver 조건**: 설정에서 입력을 허용하고 손쉬운 사용 권한이 있어야 합니다. 입력은 **신뢰하는 송신기**에서만 재생합니다. 페어링한 송신기이거나 Thunderbolt/USB 케이블로 직결한 경우이고, 이더넷은 포함하지 않습니다.
- **인증**: 모든 입력 메시지에 서명합니다(HMAC-SHA256). 같은 네트워크의 다른 기기가 키를 보낼 수 없습니다.
- **Windows 송신기**: 한국어 자판의 Shift+Space·Ctrl+Space 처리, 한/영·Caps Lock으로 Mac 입력 소스 전환, 휠 방향 설정, 눌린 수정키를 PC에 보이지 않게 가리기 등 Windows 쪽 사정을 따로 처리합니다. 자세한 내용과 한계는 [Sender_Windows/README.md](Sender_Windows/README.md#키보드마우스-공유)에 있습니다.
- **Linux 송신기**: evdev로 키보드와 마우스를 잡고 uinput으로 되돌려 줍니다. Wayland에서는 포인터 위치를 알 수 없어 가장자리 모드가 없고 단축키와 클릭만 씁니다. 마우스 스크롤 방향 반전(기본 켜짐, Windows와 같은 부호), 눌린 수식키를 PC에 보이지 않게 가리기, Receiver 입력 받기, 화면 캡처 없이 입력만 공유하는 `--input-only`를 지원합니다. 자세한 내용과 한계는 [Sender_Linux/README.md](Sender_Linux/README.md#키보드와-마우스-공유)에 있습니다.
- **한계**: 입력만 공유 중에는 Receiver에 "입력이 …에 있습니다" 알림이 뜨지 않습니다(Receiver가 스트림 화면 위에만 그립니다). 입력 공유는 클립보드를 나누지 않습니다. 복사한 텍스트와 이미지는 Receiver와 Windows Sender 사이에서만 공유합니다. 양쪽에서 켜야 하고(켜고 끄면 연결 중에도 바로 적용), 페어링했거나 케이블로 연결한 경우만이며, 암호화하지 않습니다.

다른 플랫폼의 송신기를 만들 때 따를 바이트 단위 규칙(메시지 형식, 서명, 키 매핑)은 [docs/input-sharing-protocol.md](docs/input-sharing-protocol.md)에 있습니다.

## 여러 Sender와 입력 허브

Receiver 한 대가 Sender 여러 대(Mac, Windows, Linux)를 동시에 받고, 한 Sender의 키보드·마우스를 다른 Sender로 넘길 수 있습니다. 설계 의도와 접근은 [docs/multi-sender-receiver-plan.md](docs/multi-sender-receiver-plan.md), [docs/multi-sender-input-hub.md](docs/multi-sender-input-hub.md)에 있습니다.

- **동시 수신**: Sender마다 창이 하나씩 뜨고, 연결(레인)도 따로입니다. 입력 공유는 Sender마다 독립이라 어느 Sender의 핫키든 쓸 수 있습니다. 소리와 밝기는 메인 Sender를 따릅니다.
- **입력 허브**: 소스 Sender에서 핫키(⌥Z / Alt+Z)로 입력을 iMac에 가져온 뒤, 다른 Sender의 스트림 창을 클릭하면 입력이 그 Sender로 넘어갑니다. 포인터는 클릭한 지점에서 시작합니다. 소스에서 핫키를 누르면 iMac으로 돌아오고, 한 번 더 누르면 마지막에 쓴 Sender로 갑니다. 입력이 iMac 밖에 있는 동안 iMac 포인터는 숨기고, 창 위에서는 지나가는 자리를 링으로 보여 줍니다.
- **받는 쪽 조건**: 입력을 받는 Sender가 "Receiver의 키보드·마우스 받기"를 켜 두어야 합니다(기본 꺼짐). Mac은 팝오버, Windows는 설정 카드, Linux는 웹 화면과 트레이의 "입력 받기"나 `--remote-input on`입니다. 켜지 않은 Sender는 허브 대상이 되지 않습니다. 끄면 연결 중에도 곧바로 재생을 멈추지만, 켜는 것은 연결 때 Receiver에 알리는 값이라 다음 연결부터 적용됩니다(Mac, Windows, Linux 공통). 입력은 방향마다 따로 서명합니다.
- **스크롤 방향**: 어느 Sender가 받아도 같은 방향이 되도록 Receiver가 대상 종류별로 맞춰 보냅니다. Linux Sender가 소스일 때도 Windows와 같은 부호를 기본으로 보냅니다.
- **한계**: 입력 허브의 3대 이상 동시 5K 전송 대역과 Receiver 전체 화면(Space별 이동)은 확인하지 못했거나 만들지 않았습니다.

<details>
<summary>English</summary>

The sender's keyboard and mouse drive the receiver Mac, with no separate sharing app.

- **Switching in**: a hotkey (Mac `Option+Z`, Windows `Alt+Z` by default), the receiver window's edge, or a click on the picture. Modes: off, hotkey only, hotkey + click (default), edge.
- **Coming back**: the same hotkey, a click on the receiver window, or the opposite edge. If the link drops, input returns on its own.
- **Pointer carry-over**: moving by hotkey or click continues from the same share of the picture.
- **Input only**: the picture stops and only input stays; the stream can be switched on and off.
- **Receiver conditions**: input allowed in its settings and Accessibility permission. It plays input only for a **trusted sender**: a paired one, or one on a Thunderbolt/USB cable (Ethernet does not count).
- **Authentication**: every input message is signed (HMAC-SHA256), so another device on the network cannot send keys.
- **Windows sender**: handles Korean layouts' Shift+Space and Ctrl+Space, switches the Mac's input source from the Hangul and Caps Lock keys, offers wheel direction settings, and hides modifier keys pressed while the Mac has input from the PC. Details and limits: [Sender_Windows/README.md](Sender_Windows/README.md#키보드마우스-공유).
- **Linux sender**: grabs the keyboard and mouse through evdev and passes the rest back through uinput. A Wayland client cannot know the pointer's position, so there is no edge mode: hotkey and click only. It offers reversed scroll (on by default, the same signs as the Windows sender), playing the receiver's input, hides modifier keys pressed while the Mac has input from the PC, and `--input-only` to share input with no screen capture. Details and limits: [Sender_Linux/README.md](Sender_Linux/README.md#키보드와-마우스-공유).
- **Limits**: during input only, the receiver shows no "input is on …" notice (it draws only over the stream's picture). Input sharing does not share the clipboard; copied text and images are shared only between the receiver and a Windows sender: switched on at both ends (switching it applies at once, during a connection too), on a paired or cabled connection, not encrypted.

Byte-level rules for senders on other platforms (message format, signing, key map): [docs/input-sharing-protocol.md](docs/input-sharing-protocol.md).

### Several senders and the input hub

One receiver takes several senders (Mac, Windows, Linux) at once, and one sender's keyboard and mouse can be passed on to another. Intent and approach: [docs/multi-sender-receiver-plan.md](docs/multi-sender-receiver-plan.md), [docs/multi-sender-input-hub.md](docs/multi-sender-input-hub.md).

- **Several at once**: each sender gets its own window and its own connection (lane). Input sharing is independent per sender, so any sender's hotkey works. Sound and brightness follow the main sender.
- **Input hub**: bring input to the iMac with the source sender's hotkey (⌥Z / Alt+Z), then click another sender's stream window and the input moves to that sender, with the pointer starting where you clicked. The source's hotkey returns it to the iMac, and once more goes to the last sender used. While input is away from the iMac its pointer is hidden, and over a window a ring shows where it passes.
- **Receiving side**: the sender that receives must have "accept the receiver's keyboard and mouse" on (off by default): the popover on Mac, the settings card on Windows, the web page and tray "Accept…" or `--remote-input on` on Linux. A sender without it is not a hub target. Turning it off stops playing at once, even mid-connection; turning it on is told to the receiver when connecting, so it applies from the next connection (the same on Mac, Windows and Linux). Input is signed separately in each direction.
- **Scroll direction**: the receiver adjusts the signs by kind of target so every sender gives the same direction. A Linux sender as the source sends the same signs as Windows by default.
- **Limits**: the bandwidth with three or more 5K senders at once was not measured, and a full-screen receiver (one Space per sender) is not built.

</details>

## 구성

| 폴더 | 내용 |
|---|---|
| `Sender/` | Mac 송신기(Swift) |
| `Receiver/` | Mac 수신기(Swift) |
| `Core/` | 둘이 함께 쓰는 프로토콜과 입력 라우터(Swift) |
| `Sender_Windows/` | Windows 송신기(C#) |
| `Sender_Linux/` | Linux 송신기(Rust) |
| `docs/` | 입력 공유 프로토콜, 원본 README |

빌드와 테스트:

```sh
zsh scripts/build_apps.sh                  # Mac 송신기와 수신기
swift test --package-path Core
```

Windows와 Linux 송신기의 빌드는 각 폴더의 README를 봅니다.

## 원본 Afterscreen 요약

iMac(2014년 말 이후, 5K 포함)을 Apple Silicon Mac의 확장 또는 미러 디스플레이로 씁니다. 메뉴 막대 앱 두 개(송신기, 수신기)가 케이블이나 Wi-Fi로 연결되고, 캡처 카드나 드라이버, 외부 라이브러리가 필요 없습니다.

- 빠른 케이블(Thunderbolt, USB-C, 이더넷)에서는 화면을 영상이 아니라 GPU 텍스처 블록으로 보내 글자가 선명하고 코덱 지연이 없습니다. 느린 링크에서는 움직이는 부분만 영상으로 보냅니다.
- 가장 빠른 링크를 고르고, 케이블을 꽂으면 끊김 없이 옮겨 가며, 링크가 끊겨도 세션이 이어집니다.
- 수신기는 macOS 10.15 이상(Intel, Apple Silicon)입니다. Mac의 소리와 밝기가 iMac을 따릅니다.
- 이더넷과 Wi-Fi에서는 6자리 코드로 페어링한 Mac만 연결하고, Thunderbolt/USB 케이블은 페어링 없이 연결합니다.

설치, 요구 사항, 성능표 등 전문은 [docs/original-readme.md](docs/original-readme.md)(영어)와 [README.ko.md](README.ko.md)(한국어)에 있습니다.

<details>
<summary>English</summary>

Uses an iMac (late 2014 or newer, 5K included) as an extended or mirrored display for an Apple Silicon Mac. Two menu bar apps (sender and receiver) connect over a cable or Wi-Fi, with no capture card, driver or third-party library.

- On fast cables (Thunderbolt, USB-C, Ethernet) the screen goes out as GPU texture blocks, not video: sharp text and no codec delay. On slower links only the moving parts go out as video.
- It picks the fastest link, moves to a cable plugged in mid-session without a break, and keeps the session when a link drops.
- The receiver runs on macOS 10.15 or newer (Intel or Apple Silicon). The Mac's sound and brightness follow to the iMac.
- On Ethernet and Wi-Fi only Macs paired with a 6-digit code connect; Thunderbolt and USB cables connect without pairing.

Installation, requirements and the performance table are in [docs/original-readme.md](docs/original-readme.md) (English) and [README.ko.md](README.ko.md) (Korean).

</details>

## 라이선스

MIT. [LICENSE](LICENSE)를 봅니다. iMac, Mac, macOS는 Apple Inc.의 상표이고, Afterscreen은 Apple과 제휴하거나 보증받지 않았습니다. 시연 영상은 Big Buck Bunny © 2008 Blender Foundation, [CC BY 3.0](https://creativecommons.org/licenses/by/3.0/)입니다.
