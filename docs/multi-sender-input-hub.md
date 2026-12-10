# 멀티 Sender 입력 허브 — 설계 기록

## 하려던 일

Sender 한 대(소스)의 키보드·마우스로 iMac과 다른 Sender까지 다룬다. 소스가 Mac이든 Windows든 같다. 소스는 핫키(⌥Z)로 입력을 Receiver에 넘기고, Receiver는 그 입력을 iMac에서 재생하거나 다른 Sender로 다시 보낸다.

사용자가 그리는 흐름은 이렇다.

- 소스에서 ⌥Z: 입력이 iMac으로 온다.
- iMac에서 다른 Sender의 스트림 창을 클릭: 입력이 그 Sender로 넘어가고, 포인터는 클릭한 지점에서 시작한다.
- 소스에서 다시 ⌥Z: iMac으로 돌아오고, 한 번 더 누르면 마지막에 쓴 Sender로 간다.
- 입력이 iMac에 있는 동안 소스 Sender의 포인터는 마지막 위치에 그대로 있다가, 돌아가면 거기서 시작한다.

세 Sender 사이를 도는 순환은 만들지 않는다. 소스, iMac, 마지막에 쓴 Sender의 세 곳을 오간다.

## 접근

### 라우팅은 Receiver가 한다

소스 Sender는 입력을 Receiver에 보낼 뿐 어디서 재생되는지 모른다. Receiver가 입력을 iMac에서 재생할지 다른 Sender로 전달할지 정하고, 소스에는 상태만 알린다. 이렇게 하면 소스가 Mac이든 Windows든 같은 프로토콜로 동작하고 Sender마다 허브 지식을 늘릴 필요가 없다.

프로토콜 확장은 세 가지다(자세한 형식은 `docs/input-sharing-protocol.md`).

- `Hello.remoteInput`: 이 Sender가 Receiver가 보낸 입력을 재생한다.
- `inputControl cycle`: 소스의 핫키. 입력이 이미 다른 Sender로 가 있을 때 "iMac으로 돌아오라"는 뜻이다.
- `inputControl hub`: Receiver가 소스에 알린다. 1이면 입력이 다른 Sender에서 재생 중이고, 소스의 다음 핫키는 `release` 대신 `cycle`이 된다.

소스가 핫키를 어떻게 해석하는지는 소스의 `InputRouter`가 정하므로 Receiver는 핫키 자체를 가로채지 않는다. 대신 소스를 `hub(1)` 상태에 두어 핫키가 `cycle`로 오게 한다.

### "마지막에 쓴 Sender"

`cycle`이 iMac에서 다음으로 보낼 곳은 가장 최근에 쓴 Sender다. 연결되어 있고 입력 재생을 받으며, 연결 때, 입력이 왔을 때, 창이 클릭되었을 때, 라우팅되었을 때 기록한다. 연결이 끝나면 목록에서 뺀다.

### 포인터

- 핫키로 입력이 올 때는 소스의 위치를 따라 iMac 포인터를 옮기지 않는다. 소스의 화면 위치와 iMac 위치는 비례하지 않아 포인터가 엉뚱하게 튀었다.
- 반대로 소스가 입력을 되찾을 때도 위치를 보내지 않아 소스 포인터가 마지막 위치에서 시작한다. 창을 클릭해 넘길 때만 클릭한 지점을 위치로 보낸다.
- 입력이 다른 Sender로 가 있거나 Sender 쪽으로 나간 동안 iMac 포인터는 숨긴다. iMac 마우스를 움직이거나 입력이 돌아오거나 마지막 세션이 끝나면 다시 보인다.
- 창 모드에서는 iMac 포인터가 지나가는 자리를 링으로 표시한다. 개발용 별도 창 모드는 두지 않고 `--windowed`를 기본 지원 창 표시로 취급한다.

### 스크롤 방향

두 Mac 모두 스크롤 방향을 뒤집는 도구를 쓴다. 주입한 스크롤도 이 도구가 뒤집기 때문에 재생하는 쪽이 보정해야 한다.

- Receiver는 자기 Mac에서 재생할 때 설정(휠·트랙패드 반전)을 적용한다.
- Mac 대상으로 전달할 때도 같은 값을 보내고, Mac Sender는 받은 값을 그대로 재생한다. 그래서 두 Mac에서 방향이 같다.
- Windows 대상은 `SendInput`의 부호가 반대라 수직 부호를 뒤집어 보낸다. Windows Sender의 휠 방향 설정은 바꾸지 않는다.
- 한 곳만 뒤집는 식의 Sender 쪽 보정은 한 경로를 고치면 다른 경로가 깨져서 택하지 않았다.

### 신뢰

입력은 신뢰된 Sender, 입력 공유 허용, 접근성 권한이 모두 있을 때만 받는다. 신뢰되지 않은 Sender의 핫키 진입은 거절된다. 격리망 밖(Wi-Fi 등)에서 "페어링한 Mac만" 설정이 꺼져 있으면 Sender가 키 없이 붙어 신뢰되지 않으므로 입력이 되지 않는다.

## Mac Sender: 입력 받기

Receiver가 보낸 키보드·마우스를 이 Mac에서 `CGEvent`로 재생한다.

- 기본은 꺼짐이다. 켜야 Hello에 `remoteInput`이 실린다.
- 이동은 이 Mac 포인터 기준 상대 이동이고 화면 밖으로 나가지 않는다.
- 재생한 이벤트에는 표식을 달고, 자체 입력 캡처는 표식이 있으면 통과시킨다. 재생된 ⌥Z가 로컬 입력으로 오인되지 않는다. 이를 위해 입력 캡처를 Core로 옮겼다.
- 눌린 키·버튼·수식키는 `leave`, `release`, `enter`, 세션 종료, 설정 끔, Receiver가 5초 이상 조용할 때 모두 뗀다.
- 이 Mac의 입력이 Receiver에 가 있는 동안은 재생하지 않는다(한 번에 한 방향).
- 스크롤은 Receiver가 이미 보정한 값을 그대로 재생한다.

## Windows Sender

Mac과 같은 의미를 같은 프로토콜로 구현한다.

- `Hello.remoteInput`, 수신 `inputEvent`의 `SendInput` 재생, 재생 중 로컬 캡처 무시, `leave` 때 눌린 키 해제.
- 소스일 때를 위한 `cycle`/`hub` 처리와 sender ID가 실린 핸드오버.
- 입력이 와도 포인터가 Win 창 중앙으로 튀지 않게 한다.
- 두 번째 이후 연결에서 페어링 코드를 매번 묻지 않으려면 주소를 직접 지정하지 않고 Bonjour로 찾아 연결해야 한다. 주소를 직접 지정하면 기기 ID를 알지 못해 매번 코드를 묻는다.

Windows 쪽 변경은 `win afterscreen` 세션이 따로 커밋한다.

## 메뉴 막대 표시와 Main Sender

- 연결 순서의 첫째가 Main Sender다. 새 연결은 뒤에 붙고, 끊기면 빠지며, 첫째가 끊기면 다음이 승격한다. 메뉴에서 다른 연결을 Main으로 올릴 수 있다. 순서만 바뀌고 연결은 끊기지 않는다.
- 막대 글자는 입력 위치를 나타낸다: `S` Main Sender, `R` iMac, `2`/`3` 그 순번의 Sender.
- 소리와 패널 밝기는 Main Sender만 따른다.
- 스트림 창 위치는 Sender ID 기준이다.

## Linux Sender

Mac / Windows와 같은 프로토콜.

- `Hello.remoteInput` (`AFTERSCREEN_REMOTE_INPUT=1`), 수신 `inputEvent`의 uinput 재생, `leave`/`release` 때 눌린 키 해제.
- 소스일 때를 위한 `cycle`/`hub` (`InputRouter`), hub 클릭 위치 `Position` 워프(로컬일 때).
- 스크롤: Mac과 같이 와이어 부호를 그대로 재생(수직은 Receiver가 Windows만 뒤집음).

## 남은 것

- 키맵: Sender 종류에 따른 키 대응 차이.
- 전체 화면 모드에서의 입력 허브.
