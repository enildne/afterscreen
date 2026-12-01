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
