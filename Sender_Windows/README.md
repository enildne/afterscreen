# Afterscreen Windows Sender

Windows PC 화면을 Mac **Afterscreen Receiver**(5K iMac 등)로 보내는 **Windows Sender**입니다.

## 개요

Mac **Afterscreen Sender**와 같은 프로토콜(protocol 11)로 Receiver에 연결합니다. Mac 쪽 구현(`Sender/`, `Receiver/`, `Core/`)이 정본이고, Windows는 그 동작을 C#/.NET 8 · D3D11 · Media Foundation(Intel QSV / NVIDIA)으로 포팅한 것입니다. 설계·포팅 메모는 [`docs/`](docs)를 봅니다.

## 목적

- Mac Sender와 **기능을 최대한 같게** Windows에서 송신한다.
- 최종 사용 형태: PC에 **가상 확장 모니터(VDD)** 를 두고, 그 화면을 iMac Receiver로 스트리밍한다(DisplayRole=`extend`).
- 기본 스트림·영상 레이어 크기(이 환경 기준): **2880×1620** HEVC Main10 하이브리드(움직임=영상, 정지=BC7 타일).

## Precondition (실행 전에)

앱만 빌드해서는 가상 모니터 경로가 준비되지 않습니다. 아래를 **사용자가 시스템 쪽에** 맞춰 둡니다.

### 1. Mac Receiver

- iMac(또는 지원 Mac)에서 **Afterscreen Receiver** 실행, 같은 LAN(또는 유선 링크)에서 Bonjour로 보여야 함.
- 페어링: 이더넷/Wi‑Fi는 화면에 뜨는 코드. Thunderbolt/USB 케이블(Mac–Mac, OS가 NIC를 띄운 경우)은 코드 없이 연결 가능.

### 2. Virtual Display Driver (MttVDD)

- **MikeTheTech Virtual Display Driver**(하드웨어 ID `MTT1337`) 설치.
- 설정 파일(일반 경로): `C:\VirtualDisplayDriver\vdd_settings.xml`
- **해상도 프로필에 2880×1620 @ 60 Hz가 있어야** 합니다. 예:

```xml
<resolution>
  <width>2880</width>
  <height>1620</height>
  <refresh_rate>60</refresh_rate>
</resolution>
```

- XML을 바꾼 뒤에는 드라이버/어댑터를 다시 로드하거나 PC를 재시작해 반영합니다.
- Afterscreen 앱은 연결 시 VDD 어댑터를 enable, 해제 시 disable 합니다(`VirtualDisplayControl`).  
  `SETDISPLAYCOUNT 0`으로 모니터를 끄지 않습니다 — **어댑터 PnP만** 다룹니다.
- 스모크: `Afterscreen.exe --vdd-smoke` (FLAG on일 때).

### 3. Windows 쪽 권장

- .NET 8 SDK, Windows 10/11 x64, HEVC 하드웨어 인코딩이 되는 GPU/드라이버(**Intel QSV** 또는 **NVIDIA**, 아래 [NVIDIA 인코더](#nvidia-인코더) 참고).
- 프로세스 **per-monitor DPI aware**(앱 manifest 포함).
- Bonjour/탐색용으로 방화벽이 로컬 `_afterscreen._tcp`를 막지 않을 것.
- 표시 방법: 앱에서 **확장(extend)** + 출력 모니터가 VDD(2880×1620)인지 확인.  
  CLI 예: `$env:AFTERSCREEN_OUTPUT='2880x1620'; $env:AFTERSCREEN_CODEC='hevc'`

### 4. 알아둘 한계

- **일반 USB‑C(Billboard만 잡히는 Win↔Mac)** 로는 NIC가 없어 이 앱만으로 직결 불가. TB/USB4로 P2P NIC가 뜨거나 유선 LAN/Wi‑Fi를 씁니다.
- 강제 종료(`taskkill`) 시 VDD가 켜진 채 남을 수 있음 → 정상 Quit/Disconnect, 또는 장치 관리자에서 Virtual Display Driver disable.
- QSV 인코더를 만들고 버릴 때마다 드라이버 Working Set 잔여(~수백 MB)가 남을 수 있음(재연결 시 WS 증가).

## 키보드·마우스 공유

이 PC의 키보드와 마우스로 Receiver Mac을 조작합니다. Mac Sender의 입력 공유와 같은 wire 형식(`inputEvent` 0x2A, `inputControl` 0x2B, 서명 포함)을 쓰므로 **Receiver는 수정하지 않고 쓸 수 있습니다**(입력 허브와 Sender 여러 대 동시 수신은 이후 Receiver에 추가). 규칙은 Mac 저장소 README의 "Input sharing"과 "Input authentication"입니다.

### 쓰는 법

- 설정 카드 "키보드와 마우스"에서 켭니다(기본은 꺼짐, Mac과 같음). 방식은 세 가지입니다: **단축키만**(Alt+Z로만 전환), **+ 클릭**(Receiver 창을 클릭해도 돌아옴), **+ 가장자리**(화면 가장자리를 밀어도 넘어감; 오른쪽·왼쪽·위·아래 선택).
- 기본 단축키는 **Alt+Z**(Mac의 Option+Z와 같은 키)입니다. 카드의 단축키 버튼을 눌러 Ctrl·Alt·Windows 중 하나가 든 다른 조합으로 바꿀 수 있습니다.
- **입력만 공유**: "… 화면 스트림"을 끄면 화면만 멈추고 연결과 입력 공유는 남습니다(Receiver의 `streamPause`를 받는 경우). 다시 켜면 링크 측정부터 다시 시작합니다. Receiver의 메뉴에서도 켜고 끌 수 있습니다.
- 입력이 이 PC로 돌아오면 (설정을 켠 경우) 스트리밍 중인 화면에 짧은 알림이 뜹니다. 알림 영역 아이콘의 툴팁에는 입력이 이 PC에 있으면 `S`, Receiver에 있으면 `R`이 붙습니다.

### 먼저 필요한 것

- Receiver 설정에서 입력 공유를 허용하고 손쉬운 사용 권한을 줘야 합니다(Receiver가 `inputInjection: true`를 알려 줘야 이 센더가 입력을 보냅니다).
- Receiver는 **신뢰된 센더**에게만 입력을 재생합니다: 페어링 키를 증명한 센더, 또는 Thunderbolt·USB 점대점 케이블 연결(Receiver 기준; **이더넷은 케이블로 치지 않으므로** 이더넷에서는 페어링이 필요합니다). "페어링한 Mac만"을 꺼 두면 페어링 안 된 센더는 접속은 되지만 입력은 거절됩니다. 이 센더를 한 번 페어링해 두세요(키를 가진 센더는 그 옵션이 꺼져 있어도 접속할 때 키를 증명합니다). 개발용: `AFTERSCREEN_REPAIR=1`로 코드 페어링을 다시 시작합니다.

### 동작 방식

- 키는 **위치**로 보냅니다: 스캔 코드를 USB HID usage로 바꿉니다(레이아웃과 상관없음, 한/영·한자·JIS·F13–F24 포함). Windows 키는 Command(Meta), Alt는 Option으로 갑니다. Num Lock이 만드는 가짜 Shift는 거릅니다(진짜 오른쪽 Shift는 확장 키 플래그와 함께 오므로 가상 키로 구분합니다).
- **한국어 배열**은 후크가 보기 전에 Shift+Space를 한/영 키로, Ctrl+Space를 한자 키로 바꿔 전달합니다. 이 센더는 둘을 원래의 Space(Shift+Space, Ctrl+Space)로 되돌려 보냅니다.
- **한글 입력 소스 전환**: Mac은 Shift+Space(또는 Caps Lock)로 바꿉니다. 입력이 Mac에 있는 동안 **한/영 키**와 **Caps Lock**을 Mac에 Shift+Space 한 번으로 보내는 옵션이 있습니다(둘 다 기본 켜짐, 카드에서 끔; Caps Lock을 켜 두면 Mac에서는 대문자 잠금이 걸리지 않습니다).
- 입력이 Mac에 있는 동안 **눌린 수정키(Ctrl·Alt·Shift·Windows)는 이 PC로 보이지 않습니다**: Windows 키 한 번은 시작 화면을, Ctrl 한 번은 포인터 위치 표시를, Alt 한 번은 메뉴를 여는 등 이 PC에서 따로 반응하기 때문입니다. 전환 전에 눌러 둔 키는 그 키의 뗌이 그대로 전달되어 눌린 채로 남지 않습니다.
- **휠 방향**: 위·아래(기본 반대로)와 좌·우를 카드에서 뒤집을 수 있습니다. Mac의 스크롤 설정(자연스러운 스크롤)에 맞춰 고르세요.
- 입력이 Receiver에 있는 동안 이 PC의 포인터는 가운데에 고정되고(화면 끝에 막히지 않도록), 이동량은 거기서부터의 거리입니다(포인터 가속이 적용된 값). 휠은 120단위를 모아 칸 수로 보냅니다. 클릭 횟수는 시스템의 더블클릭 시간·거리로 셉니다.
- Alt나 Windows를 누른 채 삼킨 키가 있으면 메뉴·시작 화면이 열리지 않도록 빈 키를 하나 넣습니다.
- 서명은 하지만 **암호화는 하지 않습니다**: 키 입력 내용은 네트워크에서 읽을 수 있습니다.

### Receiver의 입력 받기와 입력 허브

반대 방향도 됩니다. 설정 카드의 "…의 키보드·마우스 받기"(기본 꺼짐, 입력 공유 모드와 따로이고 끄면 곧바로 재생을 멈추고 켜면 다음 연결부터 적용)를 켜면 Hello에 `remoteInput`을 실어, Receiver가 보낸 키보드·마우스를 이 PC에서 `SendInput`으로 재생합니다. Receiver 한 대가 Sender 여러 대를 받을 때, 다른 Sender(Mac, Linux)의 입력을 Receiver가 이 PC로 넘기는 입력 허브의 대상이 되기 위한 스위치입니다. 이 PC가 소스일 때도 허브가 같이 동작합니다. 핫키로 입력을 Receiver에 가져간 뒤 다른 Sender의 창을 클릭하면 그쪽으로 넘어가고, 같은 핫키로 돌아옵니다.

- 이동량은 논리 점에 포인터가 있는 모니터의 DPI 배율을 곱해 보내고, 이 PC 화면 밖으로 나가지 않습니다.
- 스크롤은 Receiver가 이 PC의 `SendInput` 부호에 맞춰 보내 줍니다. 그래서 이 PC의 "휠 방향" 설정은 Receiver에서 오는 입력에 영향을 주지 않습니다.
- 입력은 방향마다 따로 서명합니다.
- 설계 의도와 접근은 [docs/multi-sender-input-hub.md](../docs/multi-sender-input-hub.md)에 있습니다.

### Receiver의 키보드·마우스로 이 PC 조작

Receiver Mac 자신의 키보드와 마우스로 이 PC를 조작할 수 있습니다. 위의 "…의 키보드·마우스 받기"를 켜고, Receiver 설정에서도 Sender를 조작하는 옵션을 켜야 합니다. 페어링했거나 케이블로 연결해야 합니다.

- 이 PC는 Hello에 `answersOwnInput`을 항상 싣습니다. 받기가 꺼져 있거나 재생할 수 없을 때(잠금 화면, UAC 화면)는 Receiver가 넘어오는 즉시 거절해 입력을 돌려줍니다.
- Receiver에서 넘어오는 단축키는 **Option+Z로 고정**입니다(이 PC의 단축키 설정과 별개). 방식과 가장자리는 이 PC의 입력 공유 설정을 따릅니다. 방식이 **꺼짐**이면 Receiver의 대상이 아닙니다. **+ 가장자리**면 Receiver 화면 끝을 밀어도 넘어오고, 이 PC에서 같은 가장자리를 밀면 돌아갑니다(버튼을 누른 채로는 돌아가지 않습니다).
- Receiver의 입력을 재생하는 동안에는 이 PC의 입력 후크를 내립니다. 그동안 이 PC의 키보드와 마우스는 이 PC에서만 동작하고, 단축키나 가장자리로 Receiver에 넘어가지 않습니다.
- Receiver에서 5초 동안 아무것도 오지 않으면(잠자기, 연결 끊김) 눌려 있던 키와 버튼을 떼고 후크를 다시 올립니다.

### 한계

- **Receiver의 입력으로는** 관리자 권한으로 실행한 창에 입력할 수 없고, UAC 화면과 잠금 화면에서는 재생이 안 됩니다. 재생 중에 그런 화면이 뜨면 Receiver에서 Option+Z로 빠져나와야 합니다. 그때 누르고 있던 키의 뗌이 버려질 수 있으니, 키가 눌린 것처럼 동작하면 그 키를 한 번 눌렀다 떼 주세요.
- **입력만 공유**(화면 스트림 끔) 중에는 Receiver 쪽에 "입력이 …에 있습니다" 알림이 뜨지 않습니다. Receiver가 알림을 받은 화면 위에만 그리기 때문이며, Windows로 돌아올 때의 알림은 정상으로 뜹니다.
- Ctrl+Space(macOS 기본 입력 소스 전환 단축키)는 Mac에서 **누르고 있어야** 입력 소스가 바뀝니다. Receiver가 재생하는 키 이벤트에서 오는 동작으로, Shift+Space와 Caps Lock(위 옵션)은 한 번 눌러서 바뀝니다.
- 관리자 권한으로 실행한 창과 UAC 화면의 입력은 일반 권한 프로세스의 후크로 가로챌 수 없습니다. Ctrl+Alt+Del, Win+L도 마찬가지입니다.
- 저수준 후크와 키 입력 전송이라 백신이 키 입력 감시로 오탐할 수 있습니다(코드 서명 없음).
- 후크는 콜백이 약 300 ms 넘게 걸리면 Windows가 말없이 떼어 냅니다. 콜백은 큐에 넣고 바로 돌아오게 만들었고, 4초마다 후크가 살아 있는지 확인해(보이지 않는 키 하나를 보내 후크가 듣는지 봄) 죽었으면 다시 붙입니다.

### 진단·개발용

- `AFTERSCREEN_INPUT=hotkeyOnly|hotkey|edge`, `AFTERSCREEN_INPUT_SIDE=right|left|top|bottom`: CLI에서 입력 공유를 켭니다.
- `AFTERSCREEN_INPUT_PROBE=1`: 입력 채널이 서면 실제 입력을 보내지 않고 입력을 Receiver에 6.5초 줬다가 돌려받아, Receiver가 서명된 keepalive에 응답하는지 확인합니다.
- `AFTERSCREEN_INPUT_ONLY_TEST=1`: 스트림을 멈추고(입력만 공유) 입력이 되는지 확인한 뒤 다시 켭니다.
- `AFTERSCREEN_INPUT_VERBOSE=1`: 주고받는 제어 메시지와 수정키 이벤트를 출력합니다.
- 테스트: Mac의 고정 벡터(`InputAuthTests`, `InputWireTests`)와 라우터 테스트(`InputRouterTests`)를 C#으로 옮겼고, `FakeReceiver`가 증명·서명·keepalive 응답을 Receiver와 같은 규칙으로 검사합니다.

### 아직 확인하지 못한 것

- 후크로 가로챈 이 PC의 실제 키보드와 마우스로 Mac을 오래 쓰는 것: 포인터 고정, 스크롤 방향, 모든 키(특히 한/영, 오른쪽 Shift, 방향키)의 재생. 사용하면서 보완합니다.
- 다중 모니터·DPI가 섞인 구성에서의 가장자리 전환.
- 가장자리 방식과 전체 화면 가장자리의 실사용.

## 복사한 글·그림 공유

설정의 "복사한 글과 그림을 …와 공유"(기본 꺼짐, 입력 공유와 따로)를 켜면 양쪽에서 복사한 글과 그림을 서로 붙여넣을 수 있습니다. 켜고 끄면 바로 적용됩니다. 이 방식을 모르는 이전 버전 Receiver에서는 다시 연결해야 할 수 있습니다. 이 PC의 스위치를 연결 중에 켜면 Receiver → PC 방향이, Receiver의 스위치를 연결 중에 켜면 양방향이 다음 연결부터 됩니다.

- 켜거나 연결한 **뒤에 새로 복사한 것만** 보냅니다. 받은 것은 되보내지 않습니다.
- 글은 UTF-8로 1 MiB까지, 그림은 PNG로 16 MiB까지입니다. 글과 그림이 함께 있으면 프로그램이 먼저 올린 쪽을 보냅니다. 받은 그림은 PNG와 비트맵(CF_DIB, 투명한 곳은 흰색)으로 올립니다. 파일 복사와, 모니터링·클립보드 기록·클라우드 업로드에서 제외하라는 표시가 있는 항목(비밀번호 관리자 등)은 보내지 않습니다.
- 커서 채널로 입력 메시지와 같은 서명을 붙여 보냅니다. **암호화하지 않으므로** 같은 네트워크에서 내용을 볼 수 있습니다.
- Receiver에서도 공유를 켰고(`Welcome.clipboard`), 페어링을 증명했거나 케이블(Thunderbolt/USB)로 연결된 때만 동작합니다. 페어링을 요구하지 않는 Receiver에 이더넷이나 Wi-Fi로 연결하면 공유하지 않습니다.
- 큰 그림을 보내는 동안에는 같은 채널의 입력이 잠깐 밀릴 수 있습니다(나눠 보내지 않음).
- 같은 내용을 연달아 다시 복사하면 다시 보내지 않습니다. 내용은 로그에 남기지 않습니다.

## NVIDIA 인코더

Intel + NVIDIA 듀얼 GPU 노트북에서 VDD가 **NVIDIA 어댑터**에 붙는 경우를 위한 경로입니다. 캡처와 영상 인코딩을 그 어댑터에서 함께 하고(GPU 텍스처 그대로, CPU 읽기 없음), BGRA→P010 변환도 같은 디바이스의 VideoProcessor로 합니다.

### 구현·검증한 환경

아래 **한 대의 환경에서만** 구현하고 확인했습니다.

| 항목 | 내용 |
|---|---|
| PC | Acer Predator PHN16-71 (노트북), BIOS V1.20 |
| CPU / 메모리 | Intel Core i9-13900HX (24코어 / 32스레드), 64 GB |
| GPU | NVIDIA GeForce RTX 4060 Laptop GPU (Windows 드라이버 32.0.16.2124) + 내장 Intel UHD Graphics (31.0.101.4146), 하이브리드 그래픽 |
| 내장 화면 | 2560×1600 @ 60 Hz, Intel 내장 GPU에 연결(주 모니터) |
| OS | Windows 11 Pro (10.0.26300) |
| 가상 모니터 | MikeTheTech Virtual Display Driver 11.30.4.434, 2880×1620 @ 60 Hz, 출력이 **NVIDIA 어댑터**에 붙음. 확장 모니터로 쓰며 `AFTERSCREEN_OUTPUT=1`이 이 출력 |
| 다른 가상 디스플레이 | Parsec Virtual Display Adapter 0.45.0.0이 같이 설치돼 있음(사용하지 않음) |
| 영상 인코더 | Microsoft HEVC DX12 Encoder(NVIDIA GPU의 D3D12 비디오 인코딩), HEVC Main10, GPU 제로카피 |
| Receiver | iMac (Retina 5K, 27-inch, 2017) |
| 네트워크 | 유선: Killer E3100G 2.5GbE(상대와 1 Gbps로 연결, 측정 약 0.95 Gbps). 무선: Killer Wi-Fi 6 AX1650i |
| 빌드 | net8.0-windows (.NET SDK 9.0 / 10.0으로 빌드) |

### 동작

- 캡처 모니터가 NVIDIA 어댑터에 있으면 **하이브리드(움직임=영상, 정지=BC7 타일)와 HEVC가 기본**입니다. 링크가 바뀌어 경로를 다시 고를 때도 같습니다.
- 다른 어댑터는 Mac과 같은 규칙을 따릅니다: 유선 링크가 타일을 실을 만큼 충분하면 영상 레이어 없이 타일만 보냅니다.
- 덮어쓰기: `AFTERSCREEN_HYBRID=0|1`(0 = 타일 전용, 1 = 하이브리드 강제), `AFTERSCREEN_CODEC=h264|hevc`.

### 이 경로에서 따로 처리한 것

- **색 범위**: D3D11 VideoProcessor의 RGB→YCbCr 기본 출력은 드라이버마다 다릅니다(Intel은 video range, NVIDIA는 full range). Receiver는 BT.709 video range로 고정 디코딩하므로, 입력(RGB 0–255)과 출력(BT.709 16–235) 색공간을 명시합니다. 빠지면 밝은 회색이 영상 레이어에서 흰색으로 잘립니다.
- **HEVC SPS**: DX12 인코더가 2880×1620에서 conformance window 아래쪽 오프셋을 두 배로 써서 1608줄로 디코딩됩니다. 코딩 크기와 요청 크기에서 다시 계산해 SPS를 고칩니다.
- **MFT 입력 크레딧**: `METransformNeedInput` 이벤트로만 입력 가능 상태를 정합니다. 추측으로 입력하면 MFT가 `MF_E_NOTACCEPTING`에 멈춥니다.
- **BC1**: 평탄한 회색 블록이 565 반올림으로 녹색 쪽으로 기울지 않게 끝점을 탐색합니다.

### 아직 확인하지 못한 것

- 다른 NVIDIA GPU·드라이버, AMD GPU는 확인하지 않았습니다.
- NVIDIA 자체 NVENC MFT(`NVIDIA HEVC Encoder MFT`)는 DXGI 디바이스 매니저와 활성화할 때 `E_UNEXPECTED`로 실패해서 Microsoft DX12 인코더로 폴백합니다. 둘 다 GPU 하드웨어 인코딩이지만 원인은 찾지 못했습니다.
- 연결 직후 약 1초 동안 `sent=0`이 한 번 나옵니다.
- 메모리(이 환경에서 측정): 스트리밍 엔진은 하이브리드 약 340–400 MB, 타일 전용 약 170 MB, 앱 전체는 약 700 MB 안팎이며 시간이 지나도 늘지 않았습니다.

### 진단 도구

- `Afterscreen.Sender.exe monitors` / `gpu-path`: 캡처와 인코딩이 어느 어댑터에 놓이는지 출력합니다.
- `decode-check`: 실제 인코더로 페이지 같은 화면을 인코딩하고 Windows HEVC 디코더로 풀어서 영역별 색을 출력합니다.
- `AFTERSCREEN_RECORD=경로`로 보낸 타일·영상 프레임을 기록하고, `replay-check 경로`로 Receiver와 같은 규칙으로 합성해 회색 샘플 수, 타일↔영상 톤 곡선, PNG를 얻습니다.

## 빌드·실행 (요약)

```powershell
dotnet build Afterscreen.Sender.App\Afterscreen.Sender.App.csproj -c Release
dotnet test Afterscreen.Sender.Tests -c Release
# 앱
.\Afterscreen.Sender.App\bin\Release\net8.0-windows\Afterscreen.exe
# CLI
$env:AFTERSCREEN_OUTPUT='2880x1620'; $env:AFTERSCREEN_CODEC='hevc'
.\Afterscreen.Sender\bin\Release\net8.0-windows\Afterscreen.Sender.exe stream auto 0
```

프로토콜 메모는 [`docs/protocol-notes.md`](docs/protocol-notes.md), GPU→QSV zero-copy 설계는 [`docs/plan-gpu-qsv-zerocopy.md`](docs/plan-gpu-qsv-zerocopy.md).
