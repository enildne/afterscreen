# Afterscreen Linux Sender

Linux(GNOME / Wayland) 화면, 또는 추가 **가상 확장 모니터**를 Mac **Afterscreen Receiver**(5K iMac 등)로 보내는 **Linux Sender**입니다. Rust로 작성했습니다.

## 개요

Mac Sender, Windows Sender와 같은 프로토콜(protocol 11)로 Receiver에 연결합니다. Receiver와 Mac Sender(`Receiver/`, `Sender/`, `Core/`)가 정본이고, 프로토콜 세부는 그쪽 소스를 기준으로 맞췄습니다.

- 화면 캡처: GNOME Mutter의 ScreenCast(D-Bus)와 PipeWire. 포털 대화상자 없이 동작하고, 전체화면 창도 DMA-BUF로 받습니다.
- 그림 전송: 움직이는 영역은 **HEVC 영상**(Intel GPU의 VA-API), 정지한 영역은 **BC7 손실 없는 타일**(Vulkan 컴퓨트). Mac Sender의 하이브리드 정책과 같습니다.
- 커서는 별도 연결로 보내서 그림이 막혀도 지연되지 않습니다. 소리도 같은 연결로 갑니다.
- 사용 형태: 브라우저 화면, 트레이 아이콘, 명령줄 중 편한 것을 쓰면 됩니다.

확인한 환경: Ubuntu 26.04, GNOME 50, Intel 내장 GPU, 2017 iMac 5K Receiver(유선 1 Gbit, Wi-Fi). 다른 환경은 확인하지 않았습니다.

## 기능

| 영역 | 상태 |
|---|---|
| Receiver 찾기 | mDNS(`_afterscreen._tcp`), Avahi 불필요 |
| 연결 | 유선(Thunderbolt/USB/이더넷 링크 로컬 주소)은 코드 없이, 이더넷·Wi-Fi는 페어링 코드(Receiver 설정 "페어링한 Mac만"을 켠 경우) |
| 화면 | 기존 모니터 미러링(`eDP-1`) 또는 가상 모니터 추가(`virtual:2880x1620`) |
| 전송 방식 | `auto`(Receiver가 HEVC를 풀면 하이브리드), `hybrid`, `tile` |
| 영상 | HEVC Main10(10비트), Main10을 못 푸는 Receiver에는 Main(8비트). 고정 QP(16~34)를 링크의 40%에 맞춰 조절 |
| 커서 | 모양과 위치, 별도 TCP 연결 |
| 소리 | 시스템 출력을 Receiver에서 재생, 이 PC는 음소거(선택) |
| 밝기 | 이 PC 화면 밝기를 Receiver가 따라감(선택, 기본 꺼짐) |
| 언어 | Receiver UI 언어를 맞춤(`korean` 기본) |
| 통계 | Receiver HUD에 CPU, GPU, 전송량, 건너뛴 프레임, 압축률 등을 Mac Sender와 같은 정의로 표시 |
| 재연결 | 링크가 끊기면 다시 찾아 연결. Receiver가 직접 끝낸 세션은 다시 연결하지 않음. GNOME 상단의 화면 공유 표시에서 공유를 멈추면(또는 셸이 다시 시작하면) 스트림이 끝나고, `run`과 트레이는 새 캡처로 다시 연결 |

## 사전 준비

- Linux에 GNOME(Wayland), PipeWire(Ubuntu 기본), VA-API 인코딩이 되는 Intel GPU.
- 패키지: `libpipewire-0.3-dev`, `libspa-0.2-dev`, `libva-dev`, `libclang-dev`, `intel-media-va-driver-non-free`, Vulkan 로더와 Intel Vulkan 드라이버(`mesa-vulkan-drivers`), Rust 툴체인. `ffmpeg`는 화질 검사 도구에만 필요합니다.
- Receiver: iMac(또는 지원 Mac)에서 **Afterscreen Receiver**를 실행하고 같은 네트워크(또는 직결 링크)에서 보여야 합니다.
- 유선 직결: 이 PC의 NIC에 IPv4 링크 로컬 주소가 있어야 합니다(NetworkManager: `ipv4.method link-local`).
- 트레이 아이콘: GNOME에서는 AppIndicator 확장이 필요합니다(Ubuntu의 `ubuntu-appindicators`).

## 빌드

```
cd Sender_Linux
cargo build --release
```

결과물은 실행 파일 하나, `target/release/afterscreen`입니다. 명령줄, 웹 UI(`ui`), 트레이(`tray`)가 모두 이 파일에 들어 있어서, 이 파일만 옮겨 두면 됩니다(공유 라이브러리인 PipeWire, libva, Vulkan은 시스템 것을 씁니다).

## 사용 방법

### 1. 브라우저 화면 (권장)

```
./target/release/afterscreen ui
```

`http://127.0.0.1:40589/?t=...` 주소가 출력됩니다. 브라우저로 열면 됩니다(포트는 기본 40589, 사용 중이면 빈 포트).

- **수신기**: 찾은 Receiver 목록과 연결 버튼. 연결 경로(자동 / 주소 지정)를 고를 수 있습니다. "자동"은 케이블 우선, Wi-Fi 주소를 고르면 그 경로로 연결합니다.
- **상태**: 연결 상태와 보낸 fps, 전송량, 인코딩 시간, CPU/GPU, 건너뛴 프레임, RTT, 재전송.
- **페어링 코드**: Receiver가 코드를 요구하면 입력창이 나타납니다. Receiver 화면의 6자리를 넣습니다.
- **설정**: 확장/미러, 가상 모니터 크기, fps, 전송 방식, GPU 타일, 밝기 따라가기, 소리, Receiver 언어. 밝기·소리는 스트리밍 중에도 바로 적용되고, 나머지는 다음 연결부터 적용됩니다. 설정은 `~/.config/afterscreen-sender/settings.json`에 저장됩니다.

보안: 서버는 `127.0.0.1`에서만 열리고, 모든 요청에 토큰(`~/.config/afterscreen-sender/ui-token`, 권한 0600)과 로컬 Host 헤더가 필요합니다. 주소는 재시작해도 같습니다. 이 토큰은 사실상 비밀번호이니 공유하지 마세요. `Ctrl-C`로 끝내면 스트림도 같이 끝납니다.

### 2. 트레이 아이콘

```
./target/release/afterscreen tray [--open]
```

위 웹 서버의 프런트엔드입니다. 트레이는 한 번에 하나만 뜨고, 이미 떠 있을 때 다시 실행하면 웹 페이지만 엽니다. 서버가 없으면 `afterscreen ui`를 띄우고, 있으면 그걸 씁니다. 메뉴: 상태, 웹 페이지 열기, 스트리밍 시작/중지(Receiver가 여러 개면 선택), 키보드·마우스 공유(모드, 스크롤 방향 반전, 수신기의 키보드·마우스 받기), 종료. 종료할 때는 트레이가 띄운 서버만 같이 내려갑니다. `--open`은 시작할 때 웹 페이지도 엽니다.

### 바탕화면 아이콘 (더블클릭)

```
scripts/make-launcher.sh [--bin 실행파일경로]
```

바탕화면에 `afterscreen-sender.desktop`을 만듭니다. 더블클릭하면 `afterscreen tray --open`이 실행됩니다. 실행 파일을 다른 곳에 복사해 두었다면 `--bin`으로 그 경로를 줍니다. 파일이 일반 파일처럼 보이면 우클릭해서 "Allow Launching"을 한 번 눌러 주세요. `scripts/make-launcher.sh --remove`로 지웁니다.

### 3. 명령줄

```
./target/release/afterscreen run --connector virtual:2880x1620
```

`run`은 Receiver를 찾고(mDNS, 포트는 고정이 아님), 로컬 서브넷 기준으로 주소를 고르고(링크 로컬 케이블 우선, 그다음 다른 IPv4), 연결해서 스트리밍합니다. 링크가 끊기면 다시 찾아 연결합니다. 종료는 `Ctrl-C`(또는 SIGTERM)입니다. Bye를 보내서 Receiver가 바로 정리합니다.

자주 쓰는 옵션:

| 옵션 | 뜻 |
|---|---|
| `--name 이름`, `--id ID` | 여러 Receiver 중 고르기(이름 일부, 또는 `discover`가 보여주는 id) |
| `--addr IP` | Receiver가 알린 주소 중 이 주소로 연결(예: Wi-Fi) |
| `--connector eDP-1` / `virtual:WxH` | 기존 모니터 미러링 / 가상 모니터 추가 |
| `--fps N`, `--path auto/tile/hybrid`, `--gpu on/off` | 프레임률, 전송 방식, GPU 타일 처리 |
| `--sound on`, `--brightness on` | 소리, 밝기 따라가기(둘 다 기본 꺼짐) |
| `--language korean/english/off` | Receiver UI 언어(기본 `korean`) |

수동 연결과 보조 명령:

```
afterscreen discover                          # Receiver 찾기: 주소, 포트, id
afterscreen pair <ip> <port> --peer <id>      # 페어링만(코드를 물어봄)
afterscreen pairs                             # 저장된 페어링 목록
afterscreen stream <ip> <port> --peer <id> ...   # 한 번 연결해서 스트리밍
```

### 페어링 코드 (Wi-Fi 등)

Receiver 설정에서 "이더넷·Wi-Fi는 페어링한 Mac만"을 켜면, 케이블이 아닌 링크로 처음 연결할 때 Receiver 화면에 6자리 코드가 나옵니다. 웹 화면의 입력창, 또는 `pair`/`stream` 실행 중 `code:` 프롬프트에 입력하면 키가 저장되고(`~/.config/afterscreen-sender/paired.json`, 권한 0600) 이후에는 코드 없이 연결됩니다.

### 소리

설정의 "소리를 수신기로"(또는 `--sound on`)를 켜면 이 PC의 기본 출력이 재생하는 소리를 Receiver에서 재생합니다. 이 PC의 출력은 그동안 음소거되고, 끄거나 스트림이 끝나면 원래대로 돌아옵니다. 비정상 종료로 음소거가 남으면 다음 시작 때 복구합니다. Receiver의 소리 크기는 Receiver 자체 볼륨을 따릅니다.

### 키보드와 마우스 공유

`--input hotkey`(단축키와 Receiver 창 클릭) 또는 `--input hotkey-only`(단축키만)로 이 PC의 키보드와 마우스를 Receiver에서 쓸 수 있습니다. 기본 단축키는 Alt+Z(`--input-hotkey`로 변경)이고, Receiver에서의 마우스 스크롤 방향은 기본으로 반전해서 보냅니다(Windows Sender와 같은 부호). `--input-reverse-scroll off`로 끌 수 있습니다(웹 화면의 "마우스 스크롤 반전"). 가장자리 모드가 없는 Linux에서는 Receiver 창이 있는 쪽을 정할 필요가 없어서 그 설정은 없습니다. Receiver가 입력 재생을 켜 두어야 하고(그렇지 않으면 "Receiver가 입력을 받지 않음"이라고 알리고 아무것도 가로채지 않습니다), 입력은 세션 비밀로 서명되어 인증된 연결로만 갑니다.

**Receiver의 입력 받기와 입력 허브**: `--remote-input on`(웹 화면의 "수신기의 키보드·마우스 받기", 트레이의 "Accept the receiver's keyboard and mouse")을 켜면 Hello에 `remoteInput`을 실어 Receiver가 보낸 키보드·마우스를 이 PC에서 재생합니다. 기본은 꺼짐입니다. 끄면 곧바로 재생을 멈추고(눌린 키도 놓습니다), 켜는 것은 Receiver에 연결 때 알리는 값이라 다음 연결부터 적용됩니다(켠 채로 연결했다면 껐다가 다시 켜도 바로 됩니다). 웹 화면과 트레이는 이 값을 파일로 실행 중인 스트림에 전하고(`--remote-input-file`), 명령줄로 직접 실행할 때는 `--remote-input on`만 있으면 됩니다. 켜 두면 다른 Sender(Mac, Windows)의 입력을 Receiver가 이 PC로 넘기는 입력 허브의 대상이 되며, 입력 공유를 끈 상태에서도 단독으로 쓸 수 있습니다. 재생은 uinput 가상 장치 하나로 하고, 입력 캡처용 가상 장치와 섞이지 않습니다. 이 PC가 소스일 때도 허브가 동작해서, 핫키로 입력을 Receiver에 가져간 뒤 다른 Sender의 창을 클릭하면 그쪽으로 넘어가고 같은 핫키로 돌아옵니다. 포인터 위치(`Position`)는 입력 공유가 켜져 있고 Receiver가 연결된 동안에만 이 PC의 포인터를 옮깁니다. 재생 중 Receiver의 keepalive(1초마다)가 5초 넘게 끊기면 눌려 있던 키와 버튼을 모두 놓아서 눌린 채로 남지 않게 합니다. 자세한 설계는 [docs/multi-sender-input-hub.md](../docs/multi-sender-input-hub.md)에 있습니다.

**부드러운 포인터**: GNOME(Mutter)은 포인터 위치를 영상 프레임과 함께만 알려 줘서, 화면이 바뀌지 않으면 Receiver의 링 커서가 초당 20~40번만 움직였습니다. 그래서 마우스·터치패드의 움직임(`/dev/input`, 읽기만 하고 잡지 않음)을 따로 읽어, 컴포지터가 마지막으로 알려 준 위치와 이동량의 비율로 8 ms마다 위치를 추정해 보냅니다. 컴포지터가 알려 주면 그 값으로 바로잡고, 알림이 250 ms 넘게 없으면 추정을 멈춥니다. 따로 켤 필요는 없고 모든 실행 방법(웹 화면, 트레이, 명령줄)에 같이 적용됩니다.

Receiver에 입력이 있는 동안 누른 수식키(Windows 키, Alt 등)는 이 PC로 전달하지 않습니다. 전달하면 Windows+C마다 이 PC의 개요 화면이 열립니다. 넘기기 전에 이 PC에서 이미 눌려 있던 수식키(단축키의 Alt)는 뗄 때 이 PC로 전달해서 눌린 채로 남지 않게 합니다.

**화면 없이 입력만 공유**: `afterscreen stream <host> <port> --input hotkey --input-only`는 화면 캡처와 인코더 없이 연결하고 입력 채널만 엽니다. GNOME Mutter의 ScreenCast가 없는 데스크톱(Cinnamon 등)이나 입력만 시험할 때 씁니다. 연결 유지를 위해 1초마다 Receiver에 신호를 보내며, Receiver가 입력을 재생하지 않으면 이유를 알리고 끝납니다. 웹 화면과 트레이는 화면을 보내는 스트림만 시작합니다.

캡처는 evdev입니다. `/dev/input`의 키보드와 마우스를 잡고(grab) 가상 장치(uinput)로 되돌려 줍니다. 그래서 `/dev/input/event*`와 `/dev/uinput`을 열 권한(root, 또는 `input` 그룹과 uinput용 udev 규칙)이 필요합니다. 프로세스가 끝나면 장치는 자동으로 풀립니다.

한계:
- 가장자리 모드(`--input edge`)는 없습니다. Wayland에서는 클라이언트가 포인터의 화면 위치를 알 수 없습니다.
- 절대 좌표 장치(터치패드, 태블릿)는 건드리지 않습니다. Receiver에 입력이 있는 동안에도 이 PC의 포인터를 움직입니다.
- 입력만 공유할 때(화면 없이) Receiver 쪽 알림은 표시되지 않습니다.
- 실제 하드웨어에서의 키보드·마우스 확인은 uinput 가상 장치로 한 통합 시험(`cargo test -p afterscreen-evdev` 뒤 root로 `--ignored` 실행)까지입니다.

### 부팅 시 자동 시작 (선택)

`scripts/install-service.sh`는 바이너리를 `~/.local/bin`에 복사하고 systemd 사용자 서비스를 만듭니다. 아무것도 자동으로 켜지 않으며 `--enable`을 줘야 시작합니다. `--remove`로 되돌립니다. 서비스에는 키보드가 없으므로 코드가 필요한 링크는 미리 한 번 페어링해 두세요.

## 환경 변수

| 변수 | 뜻 |
|---|---|
| `AFTERSCREEN_NO_GPU=1` | CPU 타일 경로 사용 |
| `AFTERSCREEN_NO_ZEROCOPY=1` | 영상을 CPU를 거쳐 올림 |
| `AFTERSCREEN_NO_DMABUF=1` | 공유 메모리 캡처(전체화면 미러링은 프레임이 오지 않음) |
| `AFTERSCREEN_MAIN8=1` | HEVC Main(8비트)을 강제 |
| `AFTERSCREEN_PROBE_THREADS=N` | 변화 검출 스레드 수 |
| `AFTERSCREEN_DEBUG_FRAMES=1`, `AFTERSCREEN_DEBUG_CURSOR=1` | 디버그 출력 |

## 구조

```
Sender_Linux/
  crates/
    afterscreen-protocol     프레이밍, 메시지, 페어링, 핸드오버, 타일 프레임 (OS API 없음)
    afterscreen-transport    TCP 연결, 우선순위 큐, TCP_INFO
    afterscreen-discovery    mDNS 탐색
    afterscreen-tiles        BC7/BC1 인코더, 변화 검출, Mac 타일 정책 (OS API 없음)
    afterscreen-capture      Mutter ScreenCast + PipeWire, 커서, DMA-BUF, 소리 캡처
    afterscreen-vaapi        libva 바인딩, HEVC 헤더와 인코더(VPP + VDEnc)
    afterscreen-gpu          Vulkan(ash) + WGSL(naga): DMA-BUF 가져오기, 스냅샷 링, 차이 검출, BC7
    afterscreen-sender       세션 흐름, 페어링 저장소, 스트림 루프, 통계, 소리, 밝기
    afterscreen-supervisor   `afterscreen run`을 자식 프로세스로 돌리며 상태·통계를 읽음
    afterscreen-web          브라우저 화면(tiny_http)
    afterscreen-tray         트레이 아이콘(ksni, `afterscreen tray`로 실행)
    afterscreen-cli          `afterscreen` 바이너리
  scripts/                   probe.sh, gen_testvectors.py, tone_compare.py, install-service.sh, make-launcher.sh
  testvectors/               프로토콜 known-answer 벡터
  docs/NEXT.md               남은 작업과 찾는 데 시간이 걸린 사실들
```

### 프레임이 가는 길

1. Mutter가 DMA-BUF에 그림을 그리면 PipeWire 콜백 안에서 GPU로 스냅샷을 뜹니다(Mutter는 수십 ms 안에 버퍼를 다시 씁니다). 느린 루프는 프레임을 쌓지 않고 버립니다.
2. GPU 차이 검출이 바뀐 64×64 타일을 알려 주고, Mac 정책이 타일마다 분류합니다. 정지한 변화는 BC7, 움직이는 곳은 영상 영역, 손실 상태로 0.1초 정지하면 BC7로 되돌립니다.
3. 움직이는 타일은 DMA-BUF를 VA-API로 가져와 P010(BT.709, 제한 범위)으로 변환하고 HEVC로 인코딩합니다. VideoFrame이 그 영역을 가리는 TileFrame보다 먼저 나갑니다.
4. BC7 영역은 컴퓨트 셰이더가 인코딩하고, 저장하거나 LZ4로 묶어 보냅니다.

## 테스트와 화질 검사

```
cargo test
```

GPU 테스트는 Intel Vulkan 장치가 없으면 건너뜁니다. 프로토콜 벡터는 Rust 코드가 아니라 명세에서 따로 쓴 `scripts/gen_testvectors.py`가 만듭니다.

- **녹화와 재생**: `afterscreen stream ... --record f.wire`로 보낸 그림 메시지를 저장하고 `afterscreen replay f.wire`로 Receiver처럼 합성해 PNG(`out/replay/`)로 씁니다. 프로토콜 규칙(영상 먼저, 키프레임, 타일 형식)도 검사합니다.
- **영상 화질**: `vq-encode`, ffmpeg, `vq-compare`로 원본과 비교합니다.
- 최종 판단은 Receiver 화면을 사람이 보고 합니다. 통계는 보낸 쪽 값일 뿐입니다.

## 주의

- 녹화 파일과 `replay`가 쓴 PNG에는 그때 화면에 있던 내용이 그대로 들어 있습니다(터미널, 메일, 메신저). 공유하거나 커밋하지 마세요. `out/`은 git에서 제외되어 있습니다.
- 스트림을 멈출 때는 프로세스를 죽이지 말고 `Ctrl-C` 또는 SIGTERM을 보내세요. 그래야 Bye가 가서 Receiver가 정리합니다. 바로 다시 시작하면 Receiver가 "사용 중" 또는 "다시 연결"이라고 답할 수 있으니 5초 정도 기다리세요.
- Receiver는 한 번에 하나의 송신기만 받습니다.

## 알려진 한계와 다음 작업

`docs/NEXT.md`에 정리되어 있습니다. 주요 항목: H.264(HEVC를 못 푸는 Receiver는 타일만 받음), 케이블과 Wi-Fi 사이 전환(핸드오버), 이 PC 볼륨 따라가기와 헤드폰 감지, BC1/LZ4의 GPU화, 재생 결과의 원본 대비 수치 검사.
